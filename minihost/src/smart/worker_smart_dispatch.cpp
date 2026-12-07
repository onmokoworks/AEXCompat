#include "worker_abi_offsets.hpp"
#include "worker_smart_dispatch.hpp"

#include "generated/aex_abi_contract.hpp"
#include "gpu_memory_world_transport.hpp"
#include "premiere_gpu_filter_abi.hpp"
#include "render_pixel_transport.hpp"
#include "render_subsystem.h"
#include "worker_active_plugin_context.hpp"
#include "worker_output_coverage.hpp"
#include "worker_selector_dispatch.hpp"
#include "worker_smart_pr_gpu_host.hpp"
#include "worker_smart_runtime.hpp"
#include "worker_smart_video_frames.hpp"
#include "worker_world_registry.hpp"

#include <algorithm>
#include <cstring>
#include <iostream>
#include <string>
#include <windows.h>

namespace abi_contract = aexcompat::abi::x86_64_windows;
namespace abi_offsets = aexcompat::worker_abi_offsets;

namespace aexcompat::worker_runtime::smart_dispatch {
namespace {

class ModuleDirectoryScope {
 public:
  explicit ModuleDirectoryScope(HMODULE module) {
    const DWORD original_length = GetCurrentDirectoryW(
        static_cast<DWORD>(original_.size()), original_.data());
    const DWORD module_length = GetModuleFileNameW(
        module, module_path_.data(), static_cast<DWORD>(module_path_.size()));
    if (original_length == 0 || original_length >= original_.size() ||
        module_length == 0 || module_length >= module_path_.size())
      return;
    for (DWORD cursor = module_length; cursor > 0; --cursor) {
      if (module_path_[cursor - 1] == L'\\' || module_path_[cursor - 1] == L'/') {
        module_path_[cursor - 1] = L'\0';
        active_ = SetCurrentDirectoryW(module_path_.data()) != FALSE;
        break;
      }
    }
  }

  ~ModuleDirectoryScope() {
    if (active_) SetCurrentDirectoryW(original_.data());
  }

 private:
  bool active_{};
  std::array<wchar_t, 32768> original_{};
  std::array<wchar_t, 32768> module_path_{};
};

constexpr int32_t kSmartPreRender = 23;
constexpr int32_t kSmartRender = 24;
constexpr int32_t kSmartRenderGpu = 31;
constexpr int32_t kGpuDeviceSetup = 32;
constexpr int32_t kGpuDeviceSetdown = 33;

void* g_staged_cuda_module{};

void preload_staged_cuda_kernel() {
  using CuModuleLoad = int(__stdcall*)(void**, const char*);
  using CuModuleGetFunction = int(__stdcall*)(void**, void*, const char*);
  using CuModuleUnload = int(__stdcall*)(void*);
  const HMODULE cuda = GetModuleHandleW(L"nvcuda.dll");
  if (!cuda) return;
  auto module_load = reinterpret_cast<CuModuleLoad>(GetProcAddress(cuda, "cuModuleLoad"));
  auto get_function = reinterpret_cast<CuModuleGetFunction>(
      GetProcAddress(cuda, "cuModuleGetFunction"));
  auto module_unload = reinterpret_cast<CuModuleUnload>(
      GetProcAddress(cuda, "cuModuleUnload"));
  if (!module_load || !get_function || !module_unload) return;
  if (g_staged_cuda_module) {
    module_unload(g_staged_cuda_module);
    g_staged_cuda_module = nullptr;
  }
  std::array<wchar_t, 32768> path{};
  const DWORD length = GetModuleFileNameW(nullptr, path.data(),
                                          static_cast<DWORD>(path.size()));
  if (!length || length >= path.size()) return;
  std::wstring kernel_path(path.data(), length);
  const auto separator = kernel_path.find_last_of(L"\\/");
  if (separator == std::wstring::npos) return;
  kernel_path.resize(separator + 1);
  kernel_path += L"PTX\\CUDA\\ColorAndContrast.cubin";
  const int utf8_length = WideCharToMultiByte(CP_UTF8, 0, kernel_path.c_str(), -1,
                                               nullptr, 0, nullptr, nullptr);
  if (utf8_length <= 0) return;
  std::string utf8(static_cast<std::size_t>(utf8_length), '\0');
  WideCharToMultiByte(CP_UTF8, 0, kernel_path.c_str(), -1, utf8.data(),
                      utf8_length, nullptr, nullptr);
  void* module{};
  const int load_error = module_load(&module, utf8.c_str());
  void* function{};
  const int function_error = load_error == 0
      ? get_function(&function, module, "ColorAndContrastKernel")
      : -1;
  if (function) {
    g_staged_cuda_module = module;
  } else if (module) {
    module_unload(module);
  }
}
// `PF_RenderRequest` (AE_Effect.h) leads both selector inputs and is 44 bytes:
// rect at 0, `PF_Field` at 16, `PF_ChannelMask` at 20, then
// `preserve_rgb_of_zero_alpha`, padding, and reserved words. `bitdepth`
// follows it, and `PF_SmartRenderInput` continues with `pre_render_data`.
constexpr std::size_t kRenderRequestBytes = 44;
constexpr std::size_t kRenderRequestField = 16;
constexpr std::size_t kRenderRequestChannelMask = 20;
constexpr std::size_t kInputBitdepth = 44;
constexpr std::size_t kSmartInputPreRenderData = 48;
constexpr int32_t kFieldFrame = 0;
// Hypothesis, not an observation: AE is assumed to pass PF_ChannelMask_ARGB
// for an ordinary frame render, so 0xF is written. No probe has recorded what
// AE actually passes (the selector-timeline probe captures output_request.rect
// only). What is certain is that 0 reads as "no channel requested", and that
// PreRender and SmartRender must see the same value.
constexpr int32_t kChannelMaskArgb = 0xF;

template <typename T, std::size_t N>
void write(std::array<std::byte, N>& buffer, std::size_t offset, T value) {
  std::memcpy(buffer.data() + offset, &value, sizeof(value));
}

template <typename T, std::size_t N>
T read(const std::array<std::byte, N>& buffer, std::size_t offset) {
  T value{};
  std::memcpy(&value, buffer.data() + offset, sizeof(value));
  return value;
}

// The same accessors on a world storage (the LayerDef part).
template <typename T>
T read(const aexcompat::world_safety::EffectWorldStorage& world, std::size_t offset) {
  return read<T>(world.layer_def, offset);
}
template <typename T>
void write(aexcompat::world_safety::EffectWorldStorage& world, std::size_t offset, T value) {
  write(world.layer_def, offset, value);
}

void write_render_request(std::byte* destination,
                          const std::array<int32_t, 4>& rect) {
  std::memset(destination, 0, kRenderRequestBytes);
  std::memcpy(destination, rect.data(), sizeof(rect));
  const int32_t field = kFieldFrame;
  const int32_t channel_mask = kChannelMaskArgb;
  std::memcpy(destination + kRenderRequestField, &field, sizeof(field));
  std::memcpy(destination + kRenderRequestChannelMask, &channel_mask,
              sizeof(channel_mask));
}

}  // namespace

SelectorInputs build_selector_inputs(const std::array<int32_t, 4>& request_rect,
                                     int16_t bitdepth, void* pre_render_data) {
  SelectorInputs inputs{};
  write_render_request(inputs.pre_render.data(), request_rect);
  write<int16_t>(inputs.pre_render, kInputBitdepth, bitdepth);
  write_render_request(inputs.smart_render.data(), request_rect);
  write<int16_t>(inputs.smart_render, kInputBitdepth, bitdepth);
  write<void*>(inputs.smart_render, kSmartInputPreRenderData, pre_render_data);
  return inputs;
}

SelectorInputLayout selector_input_layout() {
  return {static_cast<int32_t>(kRenderRequestBytes),
          static_cast<int32_t>(kRenderRequestField),
          static_cast<int32_t>(kRenderRequestChannelMask),
          static_cast<int32_t>(kInputBitdepth),
          static_cast<int32_t>(kSmartInputPreRenderData)};
}

bool verify_selector_inputs() {
  const std::array<int32_t, 4> rect{3, 2, 11, 8};
  int32_t pre_render_marker = 0;
  for (const int16_t bitdepth : {int16_t{8}, int16_t{16}, int16_t{32}}) {
    const SelectorInputs inputs =
        build_selector_inputs(rect, bitdepth, &pre_render_marker);
    // The regression this guards is asymmetry: SmartRender used to get a zeroed
    // prefix while PreRender got the real one. Compare the two byte for byte
    // over the shared prefix rather than re-reading each field with the same
    // constants that wrote it.
    if (!std::equal(inputs.pre_render.begin(),
                    inputs.pre_render.begin() + kInputBitdepth + sizeof(bitdepth),
                    inputs.smart_render.begin()))
      return false;
    std::array<int32_t, 4> observed{};
    std::memcpy(observed.data(), inputs.smart_render.data(), sizeof(observed));
    if (observed != rect) return false;
    if (read<int32_t>(inputs.smart_render, kRenderRequestField) != kFieldFrame)
      return false;
    if (read<int32_t>(inputs.smart_render, kRenderRequestChannelMask) !=
        kChannelMaskArgb)
      return false;
    if (read<int16_t>(inputs.smart_render, kInputBitdepth) != bitdepth) return false;
    // The request prefix must stop before `pre_render_data`: PreRender's pointer
    // has to reach SmartRender intact.
    if (read<void*>(inputs.smart_render, kSmartInputPreRenderData) !=
        static_cast<void*>(&pre_render_marker))
      return false;
    // Nothing past the pointer belongs to this builder.
    if (!std::all_of(inputs.smart_render.begin() + kSmartInputPreRenderData +
                         sizeof(void*),
                     inputs.smart_render.end(),
                     [](std::byte value) { return value == std::byte{}; }))
      return false;
  }
  return true;
}

namespace {
bool reset_smart_output(render_safety::OutputPixelBuffer& guarded,
                        std::size_t requested_size,
                        int32_t width, int32_t height, int32_t rowbytes,
                        int32_t pixel_bytes,
                        unsigned char*& destination,
                        smart_execution::Result& result) {
  if (guarded.reset(requested_size)) {
    destination = guarded.data();
    if (output_coverage::seed(destination, guarded.size(), width, height,
                              rowbytes, pixel_bytes)) return true;
  }
  result.rects_valid = false;
  result.pre_error = -3;
  result.output_allocation_failed = true;
  result.empty_result_passthrough = false;
  result.output_width = 0;
  result.output_height = 0;
  result.output_rowbytes = 0;
  result.output_origin_x = 0;
  result.output_origin_y = 0;
  return false;
}
}  // namespace

bool pr_gpu_filter_route_available() {
  return active_plugin::effect_module &&
      GetProcAddress(active_plugin::effect_module,
                     pr_gpu::kGPUFilterEntryExport) != nullptr;
}

bool dispatch_pr_gpu_filter_route(bool route_available, bool float32,
                                  bool pf_first, bool forced_retry,
                                  smart_execution::Result& result,
                                  PrGpuRouteRunner runner,
                                  void* runner_context) {
  if (!route_available || (!forced_retry && (!float32 || pf_first)) || !runner)
    return false;
  result.pr_gpu_route_attempted = true;
  return runner(runner_context);
}

bool verify_pr_gpu_route_admission() {
  struct Probe {
    int calls{};
  } probe;
  const auto runner = [](void* context) {
    ++static_cast<Probe*>(context)->calls;
    return true;
  };
  smart_execution::Result result;
  if (dispatch_pr_gpu_filter_route(false, true, false, false, result, runner,
                                   &probe) ||
      result.pr_gpu_route_attempted || probe.calls != 0)
    return false;
  const bool resident_first =
      smart_setup::run_pr_gpu_pf_first_session_attempt([&] {
        return dispatch_pr_gpu_filter_route(
            true, true, smart_setup::pr_gpu_pf_first_requested(),
            smart_setup::force_pr_gpu_retry_requested(), result, runner, &probe);
      });
  if (resident_first || result.pr_gpu_route_attempted || probe.calls != 0 ||
      smart_setup::pr_gpu_pf_first_requested())
    return false;
  if (!dispatch_pr_gpu_filter_route(true, true, false, false, result, runner,
                                    &probe) ||
      !result.pr_gpu_route_attempted || probe.calls != 1)
    return false;
  result = {};
  const bool resident_retry = [&] {
    const smart_setup::ForcePrGpuRetryScope force_retry(512);
    return smart_setup::run_pr_gpu_pf_first_session_attempt([&] {
      return dispatch_pr_gpu_filter_route(
          true, false, smart_setup::pr_gpu_pf_first_requested(),
          smart_setup::force_pr_gpu_retry_requested(), result, runner, &probe);
    });
  }();
  if (!resident_retry ||
      !result.pr_gpu_route_attempted || probe.calls != 2)
    return false;
  return true;
}

bool verify_video_frame_runtime_abi() {
  return VideoFrameCpuWorlds::verify_runtime_abi_core() &&
      pr_host::verify_frame_extent_suite_contract();
}

bool verify_video_frame_memory_fill() {
  return VideoFrameCpuWorlds::verify_memory_fill_boundary();
}

bool dispatch(const Request& request, const Hooks& hooks,
              smart_execution::Result& result, State& dispatch_state) {
  if (!request.entry || !request.input || !request.output || !request.plan ||
      !request.parameters || !request.input_world || !request.output_world ||
      !request.formats || !request.guarded || !request.destination ||
      !hooks.guarded_call || !hooks.capture_module_audit ||
      !hooks.guid_mix_in_callback ||
      !hooks.automatic_checkin)
    return false;

  const auto& plan = *request.plan;
  auto& runtime = smart::state();
  auto& params = request.parameters->params;
  namespace transport = gpu_runtime::memory_world_transport;

  // Premiere GPU-filter route (issue #1058): the VR / Immersive effect family
  // exports xGPUFilterEntry and is GPU-only - its PF SmartFX CPU path only draws
  // a "requires GPU acceleration" warning and returns 512. Drive the Premiere
  // GPU filter directly instead. Resident sessions at every depth take this
  // route only on the frame loop's retry after the PF CPU path answered
  // 512/516 (issues #1271 and #1272; 8/16 input is widened to 32f and narrowed
  // back inside run_pr_gpu_filter). Not export-first in a resident session:
  // other AE effects export
  // xGPUFilterEntry with a working PF CPU path (Levels2, Box_Blur, Lumetri,
  // DirectionalBlur, ...) and routing them here first at the default depth
  // measured as crashes and changed pixels against their PF renders. Any
  // failure falls through to the ordinary PF path below, so a genuine
  // GPU-only effect is never made worse than its pre-existing 512.
  struct PrGpuRouteContext {
    const Request& request;
    smart_execution::Result& result;
  } pr_gpu_context{request, result};
  const auto run_pr_gpu_route = [](void* opaque) {
    auto& context = *static_cast<PrGpuRouteContext*>(opaque);
    VideoFrameCpuWorlds frames;
    return pr_host::run_pr_gpu_filter(context.request, frames, context.result);
  };
  if (dispatch_pr_gpu_filter_route(
          pr_gpu_filter_route_available(), plan.float32,
          smart_setup::pr_gpu_pf_first_requested(),
          smart_setup::force_pr_gpu_retry_requested(), result, run_pr_gpu_route,
          &pr_gpu_context)) {
    result.output_coverage_external_world = true;
    return true;
  }

  std::array<std::byte, 8> gpu_setup_input{}, gpu_setup_output{};
  std::array<std::byte, 16> gpu_setup_extra{};
  const int32_t gpu_framework =
      (plan.fixture_gpu_negotiation || plan.directx_gpu_negotiation)
          ? 4
          : (plan.opencl_gpu_negotiation ? 1 : 3);
  const bool video_frame_modules_loaded =
      GetModuleHandleW(L"VideoFrame.dll") && GetModuleHandleW(L"dvamediatypes.dll");
  const bool use_video_frame_worlds = plan.float32 && !plan.missing_input &&
      video_frame_modules_loaded;
  const bool use_transport = plan.gpu_negotiation &&
      (gpu_framework == 1 || gpu_framework == 3 || gpu_framework == 4);
  VideoFrameCpuWorlds video_frame_worlds;
  const bool video_frame_adapter_ready =
      use_video_frame_worlds && video_frame_worlds.available() &&
      // The 2025 VF CPU backing changes the VR family's first PF pass
      // from a 516 refusal into a plug-in null dereference. Preserve the
      // original PF pass so the resident 512/516 GPU retry can run instead.
      !video_frame_worlds.uses_legacy_gpu_foundation();
  const bool gpu_host_ready = !plan.gpu_negotiation ||
      !video_frame_adapter_ready || video_frame_worlds.initialize_gpu_host();
  if (plan.gpu_negotiation) hooks.capture_module_audit();
  const bool hoist_gpu_device =
      plan.gpu_negotiation && request.session_gpu != nullptr && !video_frame_adapter_ready;
  bool gpu_context_started = false;
  if (hoist_gpu_device && request.session_gpu->active &&
      request.session_gpu->gpu_framework == gpu_framework &&
      request.session_gpu->gpu_device_index == plan.gpu_device_index &&
      request.session_gpu->entry == request.entry) {
    gpu_context_started = true;
    result.gpu_setup_error = 0;
    write<void*>(gpu_setup_output, abi_contract::GPU_SETUP_OUTPUT_GPU_DATA_OFFSET,
                 request.session_gpu->gpu_data);
  } else {
    if (request.session_gpu && request.session_gpu->active) {
      teardown_session_gpu_device(*request.session_gpu);
    }
    // CPU renders must not touch any GPU backend: an unconditional context
    // start loads the CUDA runtime (nvcuda.dll plus NVIDIA driver-store
    // DLLs) that the module audit cannot classify, failing every sealed
    // smart dispatch on NVIDIA machines even for pure CPU plans (issue #185).
    gpu_context_started = plan.gpu_negotiation && gpu_host_ready &&
        transport::begin_backend_context(
            gpu_framework, plan.gpu_device_index,
            gpu_framework == 3 ? video_frame_worlds.cuda_context() : nullptr);
    if (plan.gpu_negotiation) {
      write<int32_t>(gpu_setup_input, abi_contract::GPU_SETUP_INPUT_WHAT_GPU_OFFSET, gpu_framework);
      write<uint32_t>(gpu_setup_input, abi_contract::GPU_SETUP_INPUT_DEVICE_INDEX_OFFSET,
          plan.gpu_device_index);
      write<void*>(gpu_setup_extra, abi_contract::GPU_SETUP_EXTRA_INPUT_OFFSET, gpu_setup_input.data());
      write<void*>(gpu_setup_extra, abi_contract::GPU_SETUP_EXTRA_OUTPUT_OFFSET, gpu_setup_output.data());
      std::cerr << "stage:gpu_device_setup_begin\n" << std::flush;
      {
        ModuleDirectoryScope gpu_module_directory(
            GetModuleHandleW(L"GPUFoundation.dll"));
        result.gpu_setup_error = gpu_context_started
            ? hooks.guarded_call(request.entry, kGpuDeviceSetup,
                                 request.input->data(), request.output->data(),
                                 params.data(), nullptr, gpu_setup_extra.data())
            : -6;
      }
      std::cerr << "stage:gpu_device_setup_end error=" << result.gpu_setup_error
                << "\n" << std::flush;
      if (hoist_gpu_device && gpu_context_started && result.gpu_setup_error == 0) {
        request.session_gpu->active = true;
        request.session_gpu->gpu_framework = gpu_framework;
        request.session_gpu->gpu_device_index = plan.gpu_device_index;
        request.session_gpu->gpu_data =
            read<void*>(gpu_setup_output, abi_contract::GPU_SETUP_OUTPUT_GPU_DATA_OFFSET);
        request.session_gpu->entry = request.entry;
        request.session_gpu->input = request.input;
        request.session_gpu->output = request.output;
        request.session_gpu->capture_module_audit = hooks.capture_module_audit;
      }
    }
  }

  std::array<std::byte, 16> pre_callbacks{};
  std::array<std::byte, 24> pre_extra{};
  const auto& diagnostic = render::diagnostic_world_layout();
  const auto& context = render::render_context_state();
  const std::array<int32_t, 4> expected_request =
      context.has_smart_output_request ? context.smart_output_request :
      diagnostic.enabled && diagnostic.has_request_rect
          ? diagnostic.request_rect
          : (plan.partial_output_request
                 ? std::array<int32_t, 4>{3, 2, 11, 8}
                 : std::array<int32_t, 4>{0, 0, plan.width, plan.height});
  const int16_t render_bitdepth = plan.float32 ? 32 : (plan.deep16 ? 16 : 8);
  // Both selector inputs come from one builder, so SmartRender cannot be handed
  // a different request or bitdepth than PreRender was (issue #699).
  // `pre_render_data` is only known after PreRender ran; it is written into the
  // SmartRender copy below.
  SelectorInputs selector_inputs =
      build_selector_inputs(expected_request, render_bitdepth, nullptr);
  std::array<std::byte, 64>& pre_input = selector_inputs.pre_render;
  if (plan.gpu_negotiation) {
    write<void*>(pre_input, abi_contract::PRE_INPUT_GPU_DATA_OFFSET,
        read<void*>(gpu_setup_output, abi_contract::GPU_SETUP_OUTPUT_GPU_DATA_OFFSET));
    write<int32_t>(pre_input, abi_contract::PRE_INPUT_WHAT_GPU_OFFSET, gpu_framework);
    write<uint32_t>(pre_input, abi_contract::PRE_INPUT_DEVICE_INDEX_OFFSET, plan.gpu_device_index);
  }
  write<void*>(pre_callbacks, abi_contract::PRE_CALLBACKS_CHECKOUT_LAYER_OFFSET,
      reinterpret_cast<void*>(&smart::pre_checkout_layer));
  write<void*>(pre_callbacks, abi_offsets::kPreCallbacksGuidMixIn, hooks.guid_mix_in_callback);
  write<void*>(pre_extra, abi_contract::PRE_EXTRA_INPUT_OFFSET, pre_input.data());
  write<void*>(pre_extra, abi_contract::PRE_EXTRA_OUTPUT_OFFSET, dispatch_state.pre_output.data());
  write<void*>(pre_extra, abi_contract::PRE_EXTRA_CALLBACKS_OFFSET, pre_callbacks.data());
  runtime.input_checkout_request.fill(-1);
  runtime.map_checkout_request.fill(-1);
  runtime.secondary_checkout_id = -1;
  runtime.width = plan.width;
  runtime.height = plan.height;
  runtime.rowbytes = plan.rowbytes;
  // `params` holds the input plus one entry per declared parameter, matching
  // the SDK's "0 = input, 1..n = param" indexing for checkout_layer.
  runtime.param_count = params.empty()
      ? 0 : static_cast<int32_t>(params.size() - 1);
  runtime.pixel_format = plan.float32 ? "argb32f" : (plan.deep16 ? "argb16" : "argb8");
  if (video_frame_adapter_ready && !plan.gpu_negotiation &&
      !video_frame_worlds.create_input(plan.width, plan.height,
                                       *request.input_world,
                                       plan.gpu_negotiation, gpu_framework))
    return false;
  // Before the selector, not after it: PreRender is where a SmartFX plug-in
  // checks its input out, and the registration that checkout leaves behind is
  // what SmartRender later hands pixels from. Assigning this only in the render
  // preamble below registered a null world for the whole negotiation (issue
  // #675). The secondary and hosted-layer worlds are already set up before
  // dispatch, so this brings the primary input in line with them.
  //
  // `output_world` deliberately stays below: nothing in PreRender reads it, and
  // publishing it early would also widen the GPU world registry's view of it
  // before the transport that backs it is prepared.
  runtime.input_world = plan.missing_input ? nullptr :
      (video_frame_adapter_ready && !plan.gpu_negotiation
          ? video_frame_worlds.input().data()
                              : request.input_world->data());
  if (video_frame_adapter_ready && !plan.gpu_negotiation) {
    // VideoFrame owns more than the public struct contents. Return the exact
    // PF_LayerDef address it created instead of the ordinary checkout-view
    // copy; its private world registry may key the PPix association by world.
    runtime.input_checkout_view_world = nullptr;
    if (!request.parameters->definitions.empty() &&
        request.parameters->definitions[0].size() >= 56 +
            video_frame_worlds.input().size())
      std::memcpy(request.parameters->definitions[0].data() + 56,
                  video_frame_worlds.input().data(),
                  video_frame_worlds.input().size());
  }
  std::cerr << "stage:smart_pre_render_begin\n" << std::flush;
  result.pre_error = (!plan.gpu_negotiation || result.gpu_setup_error == 0)
      ? hooks.guarded_call(request.entry, kSmartPreRender, request.input->data(),
                           request.output->data(), params.data(), nullptr,
                           pre_extra.data())
      : -1;
  std::cerr << "stage:smart_pre_render_end error=" << result.pre_error << "\n"
            << std::flush;
  hooks.automatic_checkin();

  render::SmartOutputBounds smart_bounds = render::prepare_smart_output_bounds(
      dispatch_state.pre_output.data(), dispatch_state.pre_output.size(), plan.pixel_bytes);
  if (diagnostic.enabled && smart_bounds.valid && !smart_bounds.empty_result)
    smart_bounds.rowbytes += diagnostic.output_row_padding;
  result.result_rect = smart_bounds.result_rect;
  result.max_result_rect = smart_bounds.max_result_rect;
  result.rects_valid = result.pre_error == 0 && smart_bounds.valid;
  result.empty_result_rect = result.rects_valid && smart_bounds.empty_result;
  // AE-equivalence for a SmartFX PreRender that promises nothing (issue #1285).
  //
  // An empty `result_rect` says the effect contributes no pixels to this
  // frame. AE does not turn that into an empty frame: the frame that reaches
  // the output is the effect's input, unchanged. Two AE 26.3x87 captures with
  // verified loaded-module identity, on the same 256x144 solid input this
  // sweep renders, both came back byte-identical to that input:
  //
  //  - Grow_Bounds.aex (`ADBE GROW BOUNDS`) advertises
  //    PF_OutFlag2_SUPPORTS_SMART_RENDER and its only entry export
  //    (`FilterMain`) has no case for PF_Cmd_SMART_PRE_RENDER (23) or
  //    PF_Cmd_SMART_RENDER (24) at all -- both fall through its `default` and
  //    return PF_Err_NONE without touching `extra`. Nothing the plug-in wrote
  //    can explain AE's frame, and AE cannot have dispatched SMART_RENDER
  //    either -- at least not consistently with anything observable here: the
  //    plug-in writes no output world, so a dispatched render would have left
  //    an unwritten buffer rather than the exact input. What that argument
  //    cannot rule out is an AE that seeds the output world with the input
  //    before the selector; the alternatives, and what would still separate
  //    them, are in `docs/TAIL_COHORT_2026-08-18.md` section 3.
  //  - Set_Channels.aex (`ADBE Set Channels`) sets `result_rect` empty
  //    explicitly, with `max_result_rect` at the full frame.
  //
  // So the host keeps skipping the render selector (below) and emits the
  // input in place of the promised-nothing frame. This is not a Classic
  // fallback: no second route runs and no selector is re-dispatched. It is
  // recorded on the frame (`empty_result_passthrough`) so a reader can never
  // mistake it for pixels the plug-in produced.
  //
  // What the copy reads is the input world this dispatch built, so `plan` --
  // host-owned, and not reachable from the plug-in -- is what describes it.
  // `plan.missing_input` is the one dispatch shape with no such buffer; GPU
  // negotiation is excluded because the pixels then live on the device rather
  // than in this world. Note that a generator-shaped effect applied to a layer
  // still has an input here (the layer), and emitting it is what AE does.
  //
  // The pixel pointer is the one field `plan` cannot vouch for: PreRender has
  // already run, and the layer ParamDef the plug-in was handed aliases this
  // world's prefix (`copy_world_into_param_def` does not re-point
  // `reserved_long4`), so a plug-in that writes through it writes the live
  // world's fields -- the #1090 shape. Resolving through the dispatch-world
  // registry is what refuses that: `register_world` captured data, rowbytes,
  // width and height when the host handed the world over, and the resolve
  // fails closed when any of them no longer match. A raw read of +24 would
  // have pointed `plan.height` rows of memcpy wherever the plug-in wanted.
  aexcompat::world_safety::DispatchWorldFormat passthrough_world{};
  const bool passthrough_world_intact =
      request.input_world &&
      aexcompat::world_safety::resolve_registered_dispatch_world(
          request.input_world->data(), passthrough_world);
  const unsigned char* passthrough_source = passthrough_world_intact
      ? static_cast<const unsigned char*>(passthrough_world.data) : nullptr;
  // The emitted frame is exactly the rect AE asked for. Width/height/rowbytes
  // and the world origin come off that rect the same way
  // `prepare_smart_output_bounds` derives them for a rendered result, so one
  // layout path serves both.
  const std::array<int32_t, 4> passthrough_rect = expected_request;
  const int32_t passthrough_width = passthrough_rect[2] - passthrough_rect[0];
  const int32_t passthrough_height = passthrough_rect[3] - passthrough_rect[1];
  // Bound the copy with what the registry captured, not with `plan`: the two
  // agree for an intact world, and if they ever disagree the resolve above has
  // already refused. The non-negative top-left is belt-and-braces -- a
  // non-empty rect contained in one anchored at the origin already has one --
  // kept because it is what makes the unsigned row arithmetic below safe to
  // read locally rather than by following `smart_rect_contained`.
  const int32_t passthrough_rowbytes = passthrough_world.rowbytes;
  result.empty_result_passthrough = result.empty_result_rect && !plan.missing_input &&
      !plan.gpu_negotiation && passthrough_source &&
      passthrough_world.rowbytes >= passthrough_world.width * plan.input_pixel_bytes &&
      passthrough_rect[0] >= 0 && passthrough_rect[1] >= 0 &&
      passthrough_width > 0 && passthrough_height > 0 &&
      render::smart_rect_contained(
          passthrough_rect,
          {0, 0, passthrough_world.width, passthrough_world.height});
  if (result.empty_result_passthrough) {
    // `max_result_rect` is deliberately left alone. `result.max_result_rect`
    // was already copied above and keeps the plug-in's own envelope, which is
    // what the report should show; nothing downstream reads the local copy.
    smart_bounds.empty_result = false;
    smart_bounds.result_rect = passthrough_rect;
    smart_bounds.width = passthrough_width;
    smart_bounds.height = passthrough_height;
    smart_bounds.rowbytes = passthrough_width * plan.pixel_bytes +
        (diagnostic.enabled ? diagnostic.output_row_padding : 0);
    smart_bounds.origin_x = passthrough_rect[0];
    smart_bounds.origin_y = passthrough_rect[1];
  }
  result.returns_extra_pixels =
      (read<uint16_t>(dispatch_state.pre_output, abi_contract::PRE_OUTPUT_FLAGS_OFFSET) & 0x1u) != 0;
  // Without RETURNS_EXTRA_PIXELS the SDK does not admit result > request. The
  // overrun is surfaced as an explicit diagnostic rather than a render
  // failure: AE silently clips, and blocking here would turn an observable
  // compatibility gap into a dead end for real-AEX observation.
  // The plug-in's own rect, not the emitted one: `result.result_rect` was
  // copied before the passthrough could overwrite `smart_bounds`, and this
  // field is about what the plug-in answered (issue #1285).
  result.result_within_request =
      render::smart_rect_contained(result.result_rect, expected_request);
  result.extra_pixels_contract_violation = result.rects_valid &&
      !result.returns_extra_pixels && !result.result_within_request;
  if (result.rects_valid &&
      (!result.empty_result_rect || result.empty_result_passthrough)) {
    const bool output_reset = reset_smart_output(
        *request.guarded,
        static_cast<std::size_t>(smart_bounds.rowbytes) * smart_bounds.height,
        smart_bounds.width, smart_bounds.height, smart_bounds.rowbytes,
        plan.pixel_bytes,
        *request.destination, result);
    // `OutputPixelBuffer::reset` preserves the previous allocation on
    // failure. The helper clears its report geometry; only a successful reset
    // may republish the destination or lay out an output world around it.
    if (output_reset) {
      if (!render::prepare_world_layout(
            *request.output_world,
            {plan.pixel_bytes,
             smart_bounds.width, smart_bounds.height, smart_bounds.rowbytes},
            *request.destination) ||
          !request.formats->register_world(request.output_world->data(),
                                           request.dispatch_pixel_format))
        result.rects_valid = false;
      // AE 25.3 observation (issue #102): the output world carries the
      // result_rect top-left as PF_LayerDef::origin_x/origin_y (offset 104/108),
      // and in_data.output_origin (276/280) is the position of the layer origin
      // inside that buffer, i.e. the negated result_rect top-left.
      write<int32_t>(*request.output_world, abi_offsets::kLayerOriginX, smart_bounds.origin_x);
      write<int32_t>(*request.output_world, abi_offsets::kLayerOriginY, smart_bounds.origin_y);
      write<int32_t>(*request.input,
                     aexcompat::abi::x86_64_windows::IN_OUTPUT_ORIGIN_X_OFFSET,
                     -smart_bounds.result_rect[0]);
      write<int32_t>(*request.input,
                     aexcompat::abi::x86_64_windows::IN_OUTPUT_ORIGIN_Y_OFFSET,
                     -smart_bounds.result_rect[1]);
      result.output_width = smart_bounds.width;
      result.output_height = smart_bounds.height;
      result.output_rowbytes = smart_bounds.rowbytes;
      // Where the emitted buffer sits in layer coordinates. For a rendered
      // result this is the plug-in's own `result_rect` top-left, which is what
      // the session already reported; for the empty-result passthrough it is the
      // request rect, and the plug-in's rect is empty and says nothing about
      // where the frame is (issue #1285).
      result.output_origin_x = smart_bounds.origin_x;
      result.output_origin_y = smart_bounds.origin_y;
      if (video_frame_adapter_ready && !plan.gpu_negotiation) {
        if (!video_frame_worlds.create_output(smart_bounds.width,
                                              smart_bounds.height,
                                              plan.gpu_negotiation,
                                              gpu_framework) ||
            !(plan.gpu_negotiation
                  ? request.formats->register_gpu_world(
                        video_frame_worlds.output().data(),
                        world_registry::kPixelFormatGpuBgra128)
                  : request.formats->register_world(
                        video_frame_worlds.output().data(),
                        world_registry::kPixelFormatArgb128))) {
          result.rects_valid = false;
        } else {
          write<int32_t>(video_frame_worlds.output(), abi_offsets::kLayerOriginX, smart_bounds.origin_x);
          write<int32_t>(video_frame_worlds.output(), abi_offsets::kLayerOriginY, smart_bounds.origin_y);
        }
      }
    }
  }
  result.roi_contract_valid = !plan.partial_output_request ||
      (runtime.input_checkout_request == expected_request &&
       runtime.map_checkout_request == expected_request &&
       result.result_rect == expected_request &&
       result.max_result_rect == expected_request);
  result.gpu_render_possible =
      (read<uint16_t>(dispatch_state.pre_output, abi_contract::PRE_OUTPUT_FLAGS_OFFSET) & 0x2u) != 0;
  result.checkout_time = runtime.checkout_time;
  result.checkout_time_step = runtime.checkout_time_step;
  result.checkout_time_scale = runtime.checkout_time_scale;

  std::array<std::byte, 24> callbacks{};
  std::array<std::byte, 16> smart_extra{};
  std::array<std::byte, 72>& smart_input = selector_inputs.smart_render;
  write<void*>(smart_input, kSmartInputPreRenderData,
               read<void*>(dispatch_state.pre_output, abi_contract::PRE_OUTPUT_PRE_RENDER_DATA_OFFSET));
  if (plan.gpu_negotiation) {
    write<void*>(smart_input, abi_contract::SMART_INPUT_GPU_DATA_OFFSET,
        read<void*>(gpu_setup_output, abi_contract::GPU_SETUP_OUTPUT_GPU_DATA_OFFSET));
    write<int32_t>(smart_input, abi_contract::SMART_INPUT_WHAT_GPU_OFFSET, gpu_framework);
    write<uint32_t>(smart_input, abi_contract::SMART_INPUT_DEVICE_INDEX_OFFSET, plan.gpu_device_index);
  }
  write<void*>(callbacks, abi_contract::SMART_CALLBACKS_CHECKOUT_LAYER_PIXELS_OFFSET,
      reinterpret_cast<void*>(&smart::checkout_pixels));
  write<void*>(callbacks, abi_contract::SMART_CALLBACKS_CHECKIN_LAYER_PIXELS_OFFSET,
      reinterpret_cast<void*>(&smart::checkin_pixels));
  write<void*>(callbacks, abi_contract::SMART_CALLBACKS_CHECKOUT_OUTPUT_OFFSET,
      reinterpret_cast<void*>(&smart::checkout_output));
  write<void*>(smart_extra, abi_contract::SMART_EXTRA_INPUT_OFFSET, smart_input.data());
  write<void*>(smart_extra, abi_contract::SMART_EXTRA_CALLBACKS_OFFSET, callbacks.data());
  runtime.output_world = video_frame_adapter_ready && !plan.gpu_negotiation
      ? video_frame_worlds.output().data() : request.output_world->data();
  if (plan.gpu_negotiation && !video_frame_adapter_ready &&
      ((!plan.missing_input && !request.formats->register_world(
            runtime.input_world, world_registry::kPixelFormatGpuBgra128)) ||
       !request.formats->register_world(
            runtime.output_world, world_registry::kPixelFormatGpuBgra128)))
    result.pre_error = 4;

  const int32_t render_selector = plan.gpu_negotiation && result.gpu_render_possible
      ? kSmartRenderGpu : kSmartRender;
  // One predicate drives the selector call, the GPU transport, and the
  // dispatch reporting, so a skipped render (empty result or rejected
  // geometry) never prepares device transport or claims a GPU dispatch.
  const bool will_dispatch = result.pre_error == 0 && result.rects_valid &&
      !result.empty_result_rect;
  result.gpu_render_dispatched = render_selector == kSmartRenderGpu && will_dispatch;
  transport::RenderTransport render_transport;
  bool transport_ready = !result.gpu_render_dispatched || !use_transport;
  bool transport_prepared = false;
  bool video_frame_gpu_ready = false;
  if (result.gpu_render_dispatched && video_frame_adapter_ready) {
    video_frame_gpu_ready =
        video_frame_worlds.create_input(plan.width, plan.height,
                                        *request.input_world, true,
                                        gpu_framework) &&
        video_frame_worlds.create_output(smart_bounds.width,
                                         smart_bounds.height, true,
                                         gpu_framework);
    transport_ready = video_frame_gpu_ready;
    if (video_frame_gpu_ready) {
      runtime.input_world = video_frame_worlds.input().data();
      runtime.output_world = video_frame_worlds.output().data();
      runtime.input_checkout_view_world = nullptr;
      for (auto& checkout : runtime.pixel_checkouts) {
        if (checkout.world == request.input_world->data()) {
          checkout.world = runtime.input_world;
          checkout.view_world = nullptr;
        }
      }
      write<int32_t>(video_frame_worlds.output(), abi_offsets::kLayerOriginX,
                     smart_bounds.origin_x);
      write<int32_t>(video_frame_worlds.output(), abi_offsets::kLayerOriginY,
                     smart_bounds.origin_y);
      if (!request.parameters->definitions.empty() &&
          request.parameters->definitions[0].size() >=
              56 + video_frame_worlds.input().size())
        std::memcpy(request.parameters->definitions[0].data() + 56,
                    video_frame_worlds.input().data(),
                    video_frame_worlds.input().size());
      transport_ready =
          request.formats->register_gpu_world(
              runtime.input_world, world_registry::kPixelFormatGpuBgra128) &&
          request.formats->register_gpu_world(
              runtime.output_world, world_registry::kPixelFormatGpuBgra128);
    }
  } else if (result.gpu_render_dispatched && use_transport) {
    transport_ready = transport::prepare_render_transport(
        request.input_world->data(), request.output_world->data(), render_transport);
    transport_prepared = transport_ready;
    // prepare_render_transport swaps each world's +24 pixel pointer to the GPU
    // device buffer (so PF_GPUDeviceSuite1::GetGPUWorldData returns it). The
    // pre-transport register_world above captured the host pointer, so re-register
    // with the device-pointer layout the plug-in actually observes during
    // dispatch; otherwise PF_GetPixelFormat's dispatch-format resolve rejects the
    // layout mismatch and the SmartRenderGPU selector fails with
    // PF_Err_OUT_OF_MEMORY (issue #305).
    if (transport_ready &&
        ((!plan.missing_input && !request.formats->register_world(
                     runtime.input_world, world_registry::kPixelFormatGpuBgra128)) ||
                !request.formats->register_world(
                     runtime.output_world, world_registry::kPixelFormatGpuBgra128))) {
      transport_ready = false;
    }
  }
  std::cerr << "stage:"
            << (result.gpu_render_dispatched ? "smart_render_gpu" : "smart_render_cpu")
            << "_begin\n" << std::flush;
  if (result.empty_result_rect && result.pre_error == 0) {
    // A legally empty result_rect renders nothing; the selector is skipped.
    // What reaches the frame is the input, copied row by row into the output
    // buffer sized above, when the passthrough conditions held (see the
    // AE-equivalence note at `empty_result_passthrough`). Both worlds are the
    // host's own guarded allocations at `plan.pixel_bytes`, and the rect was
    // checked to lie inside the input, so each row read stays in bounds. A
    // mixed-depth primary is converted into the output depth per pixel.
    result.render_error = 0;
    // The `_begin` / `_end` pair is the shape the broker turns into a stage
    // event, so the copy is on the record of an ordinary sweep and not only in
    // a close report. Every reason is a lower-case identifier, which is all the
    // broker's stage parser admits. Emitted only where a copy was on the table:
    // a frame the passthrough was never eligible for stays empty, which the
    // bucket already says, and the session's event list is capped.
    if (result.empty_result_passthrough) {
      std::cerr << "stage:smart_empty_result_passthrough_begin\n" << std::flush;
      const char* passthrough_reason = "input_copied";
      if (!result.rects_valid || !*request.destination) {
        // The output world was not laid out after all (a failed layout or
        // world registration above). Put the frame back to the answer an
        // empty result had before this passthrough existed rather than
        // reporting a size for a buffer nothing filled.
        result.empty_result_passthrough = false;
        result.output_width = 0;
        result.output_height = 0;
        result.output_rowbytes = 0;
        result.output_origin_x = 0;
        result.output_origin_y = 0;
        // The host failed to lay out or register the output world. That is not
        // the effect legitimately producing no pixels, and reporting it as one
        // would hand the session a clean empty frame for a host fault. The
        // non-empty path answers -6 for the same failure; so does this one.
        result.render_error = -6;
        passthrough_reason = "output_world_unavailable";
      } else {
        const std::size_t row = static_cast<std::size_t>(smart_bounds.width) *
            static_cast<std::size_t>(plan.pixel_bytes);
        for (int32_t y = 0; y < smart_bounds.height; ++y) {
          auto* target = *request.destination +
              static_cast<std::size_t>(y) * smart_bounds.rowbytes;
          const auto* input_row = passthrough_source +
              static_cast<std::size_t>(smart_bounds.origin_y + y) *
                  passthrough_rowbytes +
              static_cast<std::size_t>(smart_bounds.origin_x) *
                  plan.input_pixel_bytes;
          if (plan.input_pixel_bytes == plan.pixel_bytes) {
            std::memcpy(target, input_row, row);
          } else {
            for (int32_t x = 0; x < smart_bounds.width; ++x) {
              unsigned char rgba[4]{};
              render_pixel_transport::argb_to_rgba8(
                  rgba, input_row + static_cast<std::size_t>(x) * plan.input_pixel_bytes,
                  plan.input_pixel_bytes);
              render_pixel_transport::rgba8_to_argb(
                  target + static_cast<std::size_t>(x) * plan.pixel_bytes,
                  rgba, plan.pixel_bytes);
            }
          }
        }
      }
      std::cerr << "stage:smart_empty_result_passthrough_end reason="
                << passthrough_reason << "\n" << std::flush;
    }
  } else if (will_dispatch && transport_ready) {
    if (plan.gpu_negotiation) hooks.capture_module_audit();
    runtime.gpu_render_dispatched = result.gpu_render_dispatched;
    result.selector_dispatched = true;
    if (gpu_framework == 3 && result.gpu_render_dispatched)
      preload_staged_cuda_kernel();
    // Snapshot around this one call so `selector_failure_substituted` names
    // the Smart Render selector and nothing else in the frame (issue #1271).
    const uint64_t substitutions_before =
        selector_dispatch_telemetry().substituted_selector_failures;
    result.selector_error = hooks.guarded_call(request.entry, render_selector,
        request.input->data(), request.output->data(), params.data(), nullptr,
        smart_extra.data());
    result.selector_failure_substituted =
        selector_dispatch_telemetry().substituted_selector_failures !=
        substitutions_before;
    // A plug-in may use PF_CHECKOUT_PARAM from SMART_RENDER as well as from
    // SMART_PRE_RENDER. Those selector-local values are host-owned and must be
    // checked back in when the selector returns, just like the pre-render set.
    hooks.automatic_checkin();
    runtime.gpu_render_dispatched = false;
    result.render_error = result.selector_error;
  } else {
    // Invalid geometry (rects_valid false with a successful pre-render) lands
    // here too: dispatching into the stale full-frame output world would turn
    // the rejected rects into a silent render, so the run fails explicitly.
    result.render_error = result.pre_error == 0 ? -6 : -1;
  }
  if (transport_prepared) {
    // Free the device allocations and restore each world's +24 host pointer
    // whenever the transport was prepared, even if the device-pointer re-register
    // above failed and suppressed the selector, so a prepared transport never
    // leaks its allocations (#305 review).
    if (!transport::finish_render_transport(render_transport) && result.render_error == 0)
      result.render_error = -6;
    // finish_render_transport restored +24 to the host pointer; re-register the
    // host layout so a post-dispatch PF_GetPixelFormat (e.g. a plug-in that
    // queries a render world during GPU device setdown) resolves the current
    // layout instead of the now-stale device pointer (mirror of #305).
    if (!plan.missing_input)
      request.formats->register_world(request.input_world->data(),
                                      world_registry::kPixelFormatGpuBgra128);
    request.formats->register_world(request.output_world->data(),
                                    world_registry::kPixelFormatGpuBgra128);
  }
  if (video_frame_gpu_ready && result.render_error == 0) {
    bool output_copied = false;
    try {
      output_copied = video_frame_worlds.copy_output_to(*request.output_world);
    } catch (const std::exception& error) {
    } catch (...) {
    }
    if (!output_copied) result.render_error = -6;
  }
  if (video_frame_adapter_ready && result.selector_dispatched &&
      !plan.gpu_negotiation && result.render_error == 0 &&
      !video_frame_worlds.copy_output_to(*request.output_world))
    result.render_error = -6;
  result.output_coverage_external_world = transport_prepared ||
      video_frame_gpu_ready ||
      (video_frame_adapter_ready && result.selector_dispatched &&
       !plan.gpu_negotiation);
  std::cerr << "stage:"
            << (result.gpu_render_dispatched ? "smart_render_gpu" : "smart_render_cpu")
            << "_end error=" << result.render_error << "\n" << std::flush;
  const bool keep_gpu_device_for_session =
      hoist_gpu_device && request.session_gpu->active;
  if (plan.gpu_negotiation && !keep_gpu_device_for_session && result.gpu_setup_error == 0) {
    std::array<std::byte, 16> setdown_input{};
    std::array<std::byte, 8> setdown_extra{};
    write<void*>(setdown_input, abi_contract::GPU_SETDOWN_INPUT_GPU_DATA_OFFSET,
        read<void*>(gpu_setup_output, abi_contract::GPU_SETUP_OUTPUT_GPU_DATA_OFFSET));
    write<int32_t>(setdown_input, abi_contract::GPU_SETDOWN_INPUT_WHAT_GPU_OFFSET, gpu_framework);
    write<uint32_t>(setdown_input, abi_contract::GPU_SETDOWN_INPUT_DEVICE_INDEX_OFFSET,
        plan.gpu_device_index);
    write<void*>(setdown_extra, abi_contract::GPU_SETDOWN_EXTRA_INPUT_OFFSET, setdown_input.data());
    hooks.capture_module_audit();
    std::cerr << "stage:gpu_device_setdown_begin\n" << std::flush;
    {
      // Dispatched before FRAME_SETDOWN but ranked behind it in the session
      // frame's precedence, so the first-non-zero attribution rule does not
      // cover it: neither its own answer nor its fault is recorded here, and
      // the session frame names the fault from `gpu_setdown_exception_code`
      // when this arm is the one it reports (issue #983).
      const SelectorFaultAttributionPause pause;
      result.gpu_setdown_error = invoke_entry_seh(request.entry, kGpuDeviceSetdown,
          request.input->data(), request.output->data(), params.data(), nullptr,
          setdown_extra.data(), &result.gpu_setdown_exception_code);
    }
    std::cerr << "stage:gpu_device_setdown_end error=" << result.gpu_setdown_error
              << "\n" << std::flush;
  }
  if (plan.gpu_negotiation) hooks.capture_module_audit();
  if (plan.gpu_negotiation && !keep_gpu_device_for_session && gpu_context_started &&
      !transport::end_backend_context(gpu_framework) && result.gpu_setdown_error == 0)
    result.gpu_setdown_error = -6;
  if (video_frame_gpu_ready) {
    void* pre_render_data = read<void*>(dispatch_state.pre_output, abi_contract::PRE_OUTPUT_PRE_RENDER_DATA_OFFSET);
    if (auto cleanup =
            read<void(__cdecl*)(void*)>(dispatch_state.pre_output, abi_offsets::kPreOutputDeletePreRenderData)) {
      invoke_smart_pre_render_cleanup_seh(cleanup, pre_render_data);
      write<void*>(dispatch_state.pre_output, abi_contract::PRE_OUTPUT_PRE_RENDER_DATA_OFFSET, nullptr);
      write<void(__cdecl*)(void*)>(dispatch_state.pre_output, abi_offsets::kPreOutputDeletePreRenderData,
          nullptr);
    }
  }
  result.input_checkout_result_rect = runtime.input_checkout_result_rect;
  result.map_checkout_result_rect = runtime.map_checkout_result_rect;
  result.malformed_checkout_requests = runtime.malformed_checkout_requests;
  result.empty_checkout_pixel_denials = runtime.empty_checkout_pixel_denials;
  result.empty_layer_param_checkouts = runtime.empty_layer_param_checkouts;
  result.empty_layer_param_pixel_checkouts =
      runtime.empty_layer_param_pixel_checkouts;
  return true;
}

void teardown_session_gpu_device(smart_execution::SessionGpuDevice& device,
                                 int32_t* setdown_error,
                                 uint32_t* setdown_exception_code) {
  if (!device.active) return;
  int32_t local_error = 0;
  uint32_t local_exception = 0;
  if (device.entry && device.input && device.output) {
    std::array<std::byte, 16> setdown_input{};
    std::array<std::byte, 8> setdown_extra{};
    const int32_t declared_params =
        read<int32_t>(*device.input, abi_contract::IN_NUM_PARAMS_OFFSET);
    const std::size_t param_count =
        declared_params > 0 && declared_params <= 512
            ? static_cast<std::size_t>(declared_params)
            : 1u;
    std::vector<std::array<std::byte, 512>> param_storage(param_count);
    std::vector<void*> param_ptrs(param_count);
    for (std::size_t i = 0; i < param_count; ++i) {
      param_ptrs[i] = param_storage[i].data();
    }
    write<void*>(setdown_input, abi_contract::GPU_SETDOWN_INPUT_GPU_DATA_OFFSET,
                 device.gpu_data);
    write<int32_t>(setdown_input, abi_contract::GPU_SETDOWN_INPUT_WHAT_GPU_OFFSET,
                   device.gpu_framework);
    write<uint32_t>(setdown_input, abi_contract::GPU_SETDOWN_INPUT_DEVICE_INDEX_OFFSET,
                    device.gpu_device_index);
    write<void*>(setdown_extra, abi_contract::GPU_SETDOWN_EXTRA_INPUT_OFFSET,
                 setdown_input.data());
    if (device.capture_module_audit) device.capture_module_audit();
    std::cerr << "stage:gpu_device_setdown_begin\n" << std::flush;
    {
      const SelectorFaultAttributionPause pause;
      local_error = invoke_entry_seh(
          device.entry, kGpuDeviceSetdown, device.input->data(),
          device.output->data(), param_ptrs.data(), nullptr, setdown_extra.data(),
          &local_exception);
    }
    std::cerr << "stage:gpu_device_setdown_end error=" << local_error << "\n"
              << std::flush;
  }
  if (device.capture_module_audit) device.capture_module_audit();
  if (!gpu_runtime::memory_world_transport::end_backend_context(device.gpu_framework) &&
      local_error == 0)
    local_error = -6;
  if (setdown_error && *setdown_error == 0) *setdown_error = local_error;
  if (setdown_exception_code && *setdown_exception_code == 0)
    *setdown_exception_code = local_exception;
  device = {};
}

}  // namespace aexcompat::worker_runtime::smart_dispatch
