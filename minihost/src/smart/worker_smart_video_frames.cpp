#include "worker_smart_video_frames.hpp"

#include "render_subsystem.h"
#include "worker_memory_fill.hpp"
#include "worker_output_coverage.hpp"

#include <array>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <exception>
#include <memory>
#include <string>
#include <utility>
#include <windows.h>

namespace aexcompat::worker_runtime::smart_dispatch {
namespace {

// #1072:mirror AE's PTX cubins next to the staged
// worker exe so GPUFoundation's ExecutableDir()/PTX/CUDA finds Memory.cubin.
inline void ensure_ptx_at_executable_dir() {
  std::array<wchar_t, 4096> exe{};
  if (GetModuleFileNameW(nullptr, exe.data(), static_cast<DWORD>(exe.size())) == 0)
    return;
  std::wstring exe_dir(exe.data());
  auto slash = exe_dir.find_last_of(L"\\/");
  if (slash == std::wstring::npos) return;
  exe_dir.resize(slash);
  if (exe_dir.rfind(L"\\\\?\\", 0) == 0) exe_dir = exe_dir.substr(4);
  std::array<wchar_t, 4096> gf{};
  const DWORD gf_len = GetModuleFileNameW(GetModuleHandleW(L"GPUFoundation.dll"),
                                          gf.data(), static_cast<DWORD>(gf.size()));
  if (gf_len == 0) return;
  std::wstring ae_dir(gf.data(), gf_len);
  slash = ae_dir.find_last_of(L"\\/");
  if (slash == std::wstring::npos) return;
  ae_dir.resize(slash);
  if (ae_dir.rfind(L"\\\\?\\", 0) == 0) ae_dir = ae_dir.substr(4);
  CreateDirectoryW((exe_dir + L"\\PTX").c_str(), nullptr);
  for (const wchar_t* fw : {L"CUDA", L"CL", L"HLSL"}) {
    const std::wstring src = ae_dir + L"\\PTX\\" + fw;
    if (GetFileAttributesW(src.c_str()) == INVALID_FILE_ATTRIBUTES) continue;
    const std::wstring dst = exe_dir + L"\\PTX\\" + fw;
    CreateDirectoryW(dst.c_str(), nullptr);
    WIN32_FIND_DATAW fd{};
    const HANDLE h = FindFirstFileW((src + L"\\*").c_str(), &fd);
    if (h == INVALID_HANDLE_VALUE) continue;
    do {
      if (fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) continue;
      CopyFileW((src + L"\\" + fd.cFileName).c_str(),
                (dst + L"\\" + fd.cFileName).c_str(), TRUE);
    } while (FindNextFileW(h, &fd));
    FindClose(h);
  }
}

// #1072:remove the PTX cubins ensure_ptx mirrored
// into the staged worker's ExecutableDir once GPUFoundation has preloaded every
// kernel into device memory (kernel_load_action=2). The staged exe dir is a
// trusted-worker stage slot root; leaving an unexpected PTX/ subtree there makes
// the broker skip that slot forever (trusted_worker_stage.rs stage_tree_has_
// unexpected_entry), which exhausts all slots after a handful of GPU renders.
// Deleting it right after the preload keeps the slot clean for reuse. Only the
// worker's own mirror is touched (its own ExecutableDir), so there is no foreign
// path here.
inline void remove_ptx_at_executable_dir() {
  std::array<wchar_t, 4096> exe{};
  if (GetModuleFileNameW(nullptr, exe.data(), static_cast<DWORD>(exe.size())) == 0)
    return;
  std::wstring exe_dir(exe.data());
  auto slash = exe_dir.find_last_of(L"\\/");
  if (slash == std::wstring::npos) return;
  exe_dir.resize(slash);
  if (exe_dir.rfind(L"\\\\?\\", 0) == 0) exe_dir = exe_dir.substr(4);
  const std::wstring ptx = exe_dir + L"\\PTX";
  for (const wchar_t* fw : {L"CUDA", L"CL", L"HLSL"}) {
    const std::wstring dir = ptx + L"\\" + fw;
    WIN32_FIND_DATAW fd{};
    const HANDLE h = FindFirstFileW((dir + L"\\*").c_str(), &fd);
    if (h != INVALID_HANDLE_VALUE) {
      do {
        if (fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) continue;
        DeleteFileW((dir + L"\\" + fd.cFileName).c_str());
      } while (FindNextFileW(h, &fd));
      FindClose(h);
    }
    RemoveDirectoryW(dir.c_str());
  }
  RemoveDirectoryW(ptx.c_str());
}

VideoFrameRuntimeAbi select_video_frame_runtime_abi(
    FARPROC current_rowbytes, FARPROC legacy_rowbytes,
    FARPROC current_initialize, FARPROC legacy_initialize,
    bool video_frame_initialize_available) {
  if (!video_frame_initialize_available) return VideoFrameRuntimeAbi::unavailable;
  if (current_rowbytes && current_initialize) return VideoFrameRuntimeAbi::current;
  if (legacy_rowbytes && legacy_initialize) return VideoFrameRuntimeAbi::legacy;
  return VideoFrameRuntimeAbi::unavailable;
}

struct VideoFrameTypedQuery { const char* name; std::uint64_t len; };

void* query_video_frame_mapping(void* mapping, const char* name,
                                std::uint64_t len, VideoFrameRuntimeAbi abi) {
  if (!mapping || abi == VideoFrameRuntimeAbi::unavailable) return nullptr;
  auto* obj = static_cast<void***>(mapping);
  using QueryFn = void* (*)(void*, const VideoFrameTypedQuery*);
  // AE 2025's VF::GetGPUIVFFromPFEffectWorld calls slot 0 on the mapping
  // object; the 2026 interface recovered for #1072 uses slot 1. AE 2024
  // also uses slot 1 but fails the separate VF::Initialize(bool) export gate.
  const size_t slot = abi == VideoFrameRuntimeAbi::legacy ? 0 : 1;
  VideoFrameTypedQuery query{name, len};
  return reinterpret_cast<QueryFn>((*obj)[slot])(mapping, &query);
}

// #1072:query a GPU VideoFrame's typed memory-access
// interfaces (Contrast FUN_1800078c0/FUN_180007980). `mapping` is the object at
// InterfaceRef slot [8] of GetGPUIVFFromPFEffectWorld's 24-byte return, NOT the
// IVideoFrame at [0]. The query-by-type-name vtable slot is versioned below.
// This dereferences a vtable on `mapping` whose layout was recovered from the
// RE of the color family; a GPU frame whose mapping object has a different shape
// than the one observed there could fault. That is crash-contained by the worker
// process floor (separate process + Job Object + minidump), not turned into a
// structured diagnostic here — the transport is only reached for effects that
// already advertise GPU F32 render and returned 14 on the CPU path.
inline bool gpu_frame_device_memory(void* mapping, void** out_ptr,
                                    int32_t* out_rowbytes,
                                    VideoFrameRuntimeAbi abi) {
  if (!mapping) return false;
  void* gpu_access = query_video_frame_mapping(
      mapping, "VF::IGPUVideoFrameMemoryAccess>(void)", 30, abi);
  void* pixel_access = query_video_frame_mapping(
      mapping, "VF::IVideoFrame2DPixelMemoryAccess>(void)", 34, abi);
  if (!gpu_access || !pixel_access) return false;
  auto* g = static_cast<void***>(gpu_access);
  auto* p = static_cast<void***>(pixel_access);
  *out_ptr = reinterpret_cast<void* (*)(void*)>((*g)[0])(gpu_access);
  *out_rowbytes = reinterpret_cast<int32_t (*)(void*)>((*p)[1])(pixel_access);
  return *out_ptr != nullptr && *out_rowbytes > 0;
}

}  // namespace

bool VideoFrameCpuWorlds::available() {
  // Cache the full resolution result, not a re-derived subset: an earlier
  // version recomputed a 15-of-30 proc AND on the resolved_ fast path, so if a
  // proc that only the slow path checks failed to resolve, the first call
  // returned false while every later call returned true. That split masked the
  // two AE-2026 export renames this adapter needs (format_rowbytes and
  // GF::Initialize) and made video_frame_worlds look ready when it was not.
  if (resolved_) return available_;
  resolved_ = true;
  const HMODULE video_frame = GetModuleHandleW(L"VideoFrame.dll");
  const HMODULE dva_media_types = GetModuleHandleW(L"dvamediatypes.dll");
  const HMODULE gpu_foundation = GetModuleHandleW(L"GPUFoundation.dll");
  const HMODULE asl_foundation = GetModuleHandleW(L"ASLFoundation.dll");
  if (!video_frame || !dva_media_types || !gpu_foundation || !asl_foundation)
    return false;
  // GPUFoundation retains VideoFrame-backed device/frame objects for the
  // worker lifetime. Some effects release their own final VideoFrame import
  // during SEQUENCE_SETDOWN; without a host lifetime pin that unloads the DLL
  // while GPUFoundation still holds those objects and its next release calls
  // through unmapped VideoFrame code.
  HMODULE pinned_video_frame{};
  if (!GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN, L"VideoFrame.dll",
                          &pinned_video_frame))
    return false;
  create_ = reinterpret_cast<CreateWorld>(GetProcAddress(video_frame,
      "?NewPF_WorldWithNewVideoFrame@VF@@YA_NIIUPixelFormat@dvamediatypes@@"
      "AEBVPixelAspectRatio@3@AEAUPF_LayerDef@@@Z"));
  dispose_ = reinterpret_cast<DisposeWorld>(GetProcAddress(video_frame,
      "?DisposePF_WorldFromVideoFrame@VF@@YAXPEAUPF_LayerDef@@@Z"));
  par_ctor_ = reinterpret_cast<ParConstructor>(GetProcAddress(
      dva_media_types, "??0PixelAspectRatio@dvamediatypes@@QEAA@II@Z"));
  const FARPROC current_rowbytes = GetProcAddress(dva_media_types,
      "?UncompressedPixelFormatRowBytes@dvamediatypes@@YA_KAEBUPixelFormat@1@H@Z");
  const FARPROC legacy_rowbytes = GetProcAddress(dva_media_types,
      "?UncompressedPixelFormatRowBytes@dvamediatypes@@YA_KUPixelFormat@1@H@Z");
  get_mapping_ = reinterpret_cast<GetWorldMapping>(GetProcAddress(video_frame,
      "?GetPFWorldFrameMapping@VF@@YA?AV?$InterfaceRef@"
      "UIVideoFrameMemoryAccess@VF@@@classref@dvacore@@PEAUPF_LayerDef@@@Z"));
  new_ppix_ = reinterpret_cast<NewPPixFromMapping>(GetProcAddress(video_frame,
      "?NewPPixFromVideoMemoryAccess@VF@@YAPEAPEAUPPix@@V?$InterfaceRef@"
      "UIVideoFrameMemoryAccess@VF@@@classref@dvacore@@@Z"));
  get_frame_ = reinterpret_cast<GetFrameFromPPix>(GetProcAddress(video_frame,
      "?GetVideoFrameFromPPix@VF@@YA?AV?$InterfaceRef@UIVideoFrame@MF@@@"
      "classref@dvacore@@PEAPEAUPPix@@@Z"));
  init_gpu_ = reinterpret_cast<InitWorldGpu>(GetProcAddress(video_frame,
      "?InitEffectWorldGPU@VF@@YAHV?$InterfaceRef@UIVideoFrame@MF@@@"
      "classref@dvacore@@AEAUPF_LayerDef@@@Z"));
  dispose_gpu_ = reinterpret_cast<DisposeWorldGpu>(GetProcAddress(video_frame,
      "?DispposeEffectWorldGPU@VF@@YAXAEAUPF_LayerDef@@@Z"));
  initialize_video_frame_ = reinterpret_cast<InitializeVideoFrame>(
      GetProcAddress(video_frame, "?Initialize@VF@@YA_NXZ"));
  shutdown_video_frame_ = reinterpret_cast<ShutdownVideoFrame>(
      GetProcAddress(video_frame, "?Shutdown@VF@@YAXXZ"));
  initialize_asl_foundation_ = reinterpret_cast<InitializeAslFoundation>(
      GetProcAddress(asl_foundation, "?Initialize@Foundation@ASL@@YAXXZ"));
  terminate_asl_foundation_ = reinterpret_cast<TerminateAslFoundation>(
      GetProcAddress(asl_foundation, "?Terminate@Foundation@ASL@@YAXXZ"));
  const FARPROC current_initialize = GetProcAddress(gpu_foundation,
      "?Initialize@GF@@YAX_N0000W4KernelLoadAction@1@@Z");
  const FARPROC legacy_initialize = GetProcAddress(gpu_foundation,
      "?Initialize@GF@@YAX_N0000W4KernelLoadAction@1@PEAX22@Z");
  abi_ = select_video_frame_runtime_abi(
      current_rowbytes, legacy_rowbytes,
      current_initialize, legacy_initialize,
      initialize_video_frame_ != nullptr);
  // Rowbytes is a capability check only; never call either export with the
  // other version's PixelFormat by-value/by-reference signature.
  format_rowbytes_ = abi_ == VideoFrameRuntimeAbi::current
      ? current_rowbytes : abi_ == VideoFrameRuntimeAbi::legacy
          ? legacy_rowbytes : nullptr;
  if (abi_ == VideoFrameRuntimeAbi::current)
    initialize_gpu_foundation_ = reinterpret_cast<InitializeGpuFoundation>(
        current_initialize);
  if (abi_ == VideoFrameRuntimeAbi::legacy)
    initialize_gpu_foundation_legacy_ =
        reinterpret_cast<InitializeGpuFoundationLegacy>(legacy_initialize);
  terminate_gpu_foundation_ = reinterpret_cast<TerminateGpuFoundation>(
      GetProcAddress(gpu_foundation, "?Terminate@GF@@YAXXZ"));
  is_gpu_foundation_initialized_ =
      reinterpret_cast<IsGpuFoundationInitialized>(GetProcAddress(
          gpu_foundation, "?IsInitialized@GF@@YA_NXZ"));
  get_primary_device_ = reinterpret_cast<GetPrimaryDevice>(GetProcAddress(
      gpu_foundation,
      "?GetPrimaryDevice@Detail@GF@@YA?AV?$shared_ptr@VDevice@GF@@@std@@"
      "W4DeviceFramework@2@@Z"));
  get_device_count_ = reinterpret_cast<GetDeviceCount>(GetProcAddress(
      gpu_foundation, "?GetDeviceCount@Detail@GF@@YAIXZ"));
  get_device_ = reinterpret_cast<GetDevice>(GetProcAddress(
      gpu_foundation,
      "?GetDevice@Detail@GF@@YA?AV?$shared_ptr@VDevice@GF@@@std@@I@Z"));
  create_gpu_frame_ = reinterpret_cast<CreateGpuFrame>(GetProcAddress(video_frame,
      "?CreateGPUVideoFrame@VF@@YAHAEAV?$InterfaceRef@UIVideoFrame@MF@@@"
      "classref@dvacore@@AEBV?$shared_ptr@VDevice@GF@@@std@@UPixelFormat@"
      "dvamediatypes@@IIVPixelAspectRatio@8@W4FieldType@8@V?$PointT@H@geom@4@"
      "_K66AEBV?$shared_ptr@$$CBVRecycledMemory@allocator@dvacore@@@6@AEBV234@@Z"));
  ensure_gpu_transfer_ = reinterpret_cast<EnsureGpuTransfer>(GetProcAddress(video_frame,
      "?EnsureGPUDeviceTransferCurrent@VF@@YAHAEAV?$shared_ptr@VGPUDeviceTransfer@VF@@@"
      "std@@AEBV?$shared_ptr@VDevice@GF@@@3@@Z"));
  create_gpu_frame_from_handle_ = reinterpret_cast<CreateGpuFrameFromHandle>(
      GetProcAddress(video_frame,
          "?CreateGPUVideoFrameFromHardwareHandle@VF@@YAHAEAV?$InterfaceRef@"
          "UIVideoFrame@MF@@@classref@dvacore@@AEBV?$shared_ptr@VDevice@GF@@@std@@"
          "AEBV?$shared_ptr@VGPUDeviceTransfer@VF@@@6@UPixelFormat@dvamediatypes@@II_K@Z"));
  get_gpu_ppix_ = reinterpret_cast<GetGpuPpix>(GetProcAddress(video_frame,
      "?GetGPUPPixFromPFEffectWorld@VF@@YAPEAPEAUPPix@@PEBUPF_LayerDef@@@Z"));
  get_gpu_frame_ = reinterpret_cast<GetGpuFrame>(GetProcAddress(video_frame,
      "?GetGPUIVFFromPFEffectWorld@VF@@YA?AV?$InterfaceRef@UIVideoFrame@MF@@@"
      "classref@dvacore@@PEBUPF_LayerDef@@@Z"));
  convert_to_gpu_ = reinterpret_cast<ConvertToGpu>(GetProcAddress(video_frame,
      "?ConvertToGPUVideoFrame@HardwareResidentVideoFrame@VF@@UEAAHAEBV?$InterfaceRef@"
      "UIVideoFrame@MF@@@classref@dvacore@@W4RenderQuality@dvamediatypes@@V?$shared_ptr@"
      "UColorConvertParams@GF@@@std@@AEBVGuid@utility@5@@Z"));
  convert_to_cpu_ = reinterpret_cast<ConvertToCpu>(GetProcAddress(video_frame,
      "?ConvertToCPUVideoFrame@HardwareResidentVideoFrame@VF@@UEAAHAEAV?$InterfaceRef@"
      "UIVideoFrame@MF@@@classref@dvacore@@@Z"));
  new_ppix_from_frame_ = reinterpret_cast<NewPPixFromFrame>(GetProcAddress(video_frame,
      "?NewPPixFromVideoFrame@VF@@YAPEAPEAUPPix@@V?$InterfaceRef@UIVideoFrame@MF@@@"
      "classref@dvacore@@@Z"));
  ppix_lock_ = reinterpret_cast<PpixLock>(
      GetProcAddress(video_frame, "ppixLockPixels"));
  ppix_unlock_ = reinterpret_cast<PpixUnlock>(
      GetProcAddress(video_frame, "ppixUnlockPixels"));
  ppix_pixels_ = reinterpret_cast<PpixPixels>(
      GetProcAddress(video_frame, "ppixGetPixels"));
  ppix_rowbytes_ = reinterpret_cast<PpixRowbytes>(
      GetProcAddress(video_frame, "ppixGetRowbytes"));
  ppix_copy_ = reinterpret_cast<PpixCopy>(
      GetProcAddress(video_frame, "ppixCopy"));
  dispose_ppix_ = reinterpret_cast<DisposePpix>(GetProcAddress(video_frame,
      "?DisposePPixFromVideoFrame@VF@@YAXPEAPEAUPPix@@@Z"));
  available_ =
      create_ && dispose_ && par_ctor_ && format_rowbytes_ && get_mapping_ && new_ppix_ &&
      get_frame_ && init_gpu_ && dispose_gpu_ && initialize_asl_foundation_ &&
      initialize_video_frame_ && shutdown_video_frame_ &&
      terminate_asl_foundation_ &&
      (initialize_gpu_foundation_ || initialize_gpu_foundation_legacy_) &&
      terminate_gpu_foundation_ && is_gpu_foundation_initialized_ &&
      get_primary_device_ && get_device_count_ && get_device_ &&
      create_gpu_frame_ && ensure_gpu_transfer_ && create_gpu_frame_from_handle_ &&
      get_gpu_ppix_ && get_gpu_frame_ && convert_to_gpu_ &&
      convert_to_cpu_ && new_ppix_from_frame_ && ppix_lock_ && ppix_unlock_ && ppix_pixels_ &&
      ppix_rowbytes_ && ppix_copy_ && dispose_ppix_;
  return available_;
}

bool VideoFrameCpuWorlds::create_input(int32_t width, int32_t height,
                                       const HostWorld& source, bool gpu,
                                       int32_t framework) {
  if (gpu) {
    input_gpu_ = create_gpu(input_, input_live_, width, height, framework);
    if (!input_gpu_) return false;
    // #1072:upload float32 input straight into the
    // GPU frame's CUDA device memory (ppixCopy does not cross CPU/GPU).
    return gpu_memcpy_frame(input_, world_pixels(source), world_i32(source, 32),
                            width, height, /*to_gpu=*/true);
  }
  return create_cpu(input_, input_live_, width, height) &&
      copy_pixels(source, input_);
}

bool VideoFrameCpuWorlds::create_output(int32_t width, int32_t height, bool gpu,
                                        int32_t framework) {
  if (gpu) {
    output_gpu_ = create_gpu(output_, output_live_, width, height, framework);
    return output_gpu_;
  }
  if (!create_cpu(output_, output_live_, width, height)) return false;
  // The plug-in sees VideoFrame's allocation, not the seeded host transport.
  // Its initialization/ownership contract is opaque; do not poison it.
  memory_fill::unavailable(memory_fill::Output, "VideoFrame_CPU_output");
  return true;
}

bool VideoFrameCpuWorlds::initialize_gpu_host() {
  return initialize_gpu_foundation_at_module_root();
}

bool VideoFrameCpuWorlds::pr_gpu_ready() {
  if (!available()) return false;
  if (!initialize_gpu_foundation_at_module_root()) return false;
  if (!owns_video_frame_ && !(owns_video_frame_ = initialize_video_frame_()))
    return false;
  // A Premiere GPU filter fetches its device itself via GF::Detail::GetDevice
  // (unlike the PF SmartFX GPU route, which is handed a device through the PF
  // GPU suite). GetDevice indexes GF's enumerated device registry, which is
  // only populated once the device list is walked - GetPrimaryDevice alone
  // does not fill it. Warm the registry so the plug-in's own GetDevice call
  // returns a live device instead of an empty shared_ptr (issue #1058).
  const uint32_t device_count = get_device_count_();
  for (uint32_t index = 0; index < device_count; ++index) {
    std::shared_ptr<void> device;
    get_device_(&device, index);
  }
  return device_count > 0;
}

bool VideoFrameCpuWorlds::pr_make_gpu_ppix(World& world, bool& live,
                                           int32_t width, int32_t height) {
  return create_gpu(world, live, width, height, /*framework=*/3);
}

bool VideoFrameCpuWorlds::pr_upload(World& world, const void* cpu,
                                    int32_t cpu_rowbytes, int32_t width,
                                    int32_t height) {
  return gpu_memcpy_frame(world, const_cast<void*>(cpu), cpu_rowbytes, width,
                          height, /*to_gpu=*/true);
}

bool VideoFrameCpuWorlds::pr_download(World& world, void* cpu,
                                      int32_t cpu_rowbytes, int32_t width,
                                      int32_t height) {
  return gpu_memcpy_frame(world, cpu, cpu_rowbytes, width, height,
                          /*to_gpu=*/false);
}

void VideoFrameCpuWorlds::pr_dispose(World& world, bool& live) {
  if (live) {
    dispose_gpu_(world.data());
    live = false;
  }
}

void* VideoFrameCpuWorlds::pr_ppix(const World& world) const {
  void* ppix{};
  std::memcpy(&ppix, world.data() + 64, sizeof(ppix));
  return ppix;
}

void VideoFrameCpuWorlds::pr_world_dims(const World& world, int32_t& width,
                                        int32_t& height) const {
  width = world_i32(world, 36);
  height = world_i32(world, 40);
}

void* VideoFrameCpuWorlds::pr_gpu_device_ptr(World& world) {
  std::array<std::byte, 24> ivf{};
  get_gpu_frame_(ivf.data(), world.data());
  void* mapping{};
  std::memcpy(&mapping, ivf.data() + 8, sizeof(mapping));
  void* dev_ptr{};
  int32_t gpu_rowbytes{};
  return gpu_frame_device_memory(mapping, &dev_ptr, &gpu_rowbytes, abi_)
      ? dev_ptr
      : nullptr;
}

bool VideoFrameCpuWorlds::copy_output_to(HostWorld& destination) {
  if (!output_live_) return false;
  if (!output_gpu_) return copy_pixels(output_, destination);
  // #1072:transfer_gpu_to_cpu does the CUDA
  // context push and the device->host copy itself.
  return transfer_gpu_to_cpu(output_, destination);
}

VideoFrameCpuWorlds::~VideoFrameCpuWorlds() {
  if (output_live_) {
    if (output_gpu_)
      dispose_gpu_(output_.data());
    else
      dispose_(output_.data());
    output_live_ = false;
  }
  if (input_live_) {
    if (input_gpu_)
      dispose_gpu_(input_.data());
    else
      dispose_(input_.data());
    input_live_ = false;
  }
}

template <typename... Args>
int32_t VideoFrameCpuWorlds::create_gpu_frame_with_empty_source(
    CreateGpuFrame create, Args... args) {
  // The final CreateGPUVideoFrame argument is const InterfaceRef<IVideoFrame>&,
  // not another shared_ptr. A 16-byte shared_ptr here made VideoFrame read an
  // adjacent pointer as the 24-byte ref's control block and increment a host
  // FrameRecord height as though it were a reference count (issue #1201).
  alignas(8) const std::array<std::byte, 24> empty_source_frame{};
  static_assert(sizeof(empty_source_frame) == 24);
  return create(args..., empty_source_frame.data());
}

template <typename AnyWorld>
int32_t VideoFrameCpuWorlds::world_i32(const AnyWorld& world,
                                       std::size_t offset) {
  int32_t value{};
  std::memcpy(&value, world.data() + offset, sizeof(value));
  return value;
}

template <typename AnyWorld>
void* VideoFrameCpuWorlds::world_pixels(const AnyWorld& world) {
  void* value{};
  std::memcpy(&value, world.data() + 24, sizeof(value));
  return value;
}

void VideoFrameCpuWorlds::release_interface_ref(
    std::array<std::byte, 24>& ref) {
  void* control{};
  std::memcpy(&control, ref.data() + 16, sizeof(control));
  if (control) {
    auto* counts = static_cast<volatile long*>(control);
    if (InterlockedDecrement(counts + 2) == 0) {
      void** vtable{};
      std::memcpy(&vtable, control, sizeof(vtable));
      reinterpret_cast<void(__cdecl*)(void*)>(vtable[0])(control);
      if (InterlockedDecrement(counts + 3) == 0)
        reinterpret_cast<void(__cdecl*)(void*)>(vtable[1])(control);
    }
  }
  ref.fill({});
}

void* VideoFrameCpuWorlds::interface_pointer(
    const std::array<std::byte, 24>& ref) {
  void* pointer{};
  std::memcpy(&pointer, ref.data(), sizeof(pointer));
  return pointer;
}

template <typename SourceWorld, typename DestinationWorld>
bool VideoFrameCpuWorlds::copy_pixels(const SourceWorld& source,
                                      DestinationWorld& destination) {
  const int32_t width = world_i32(source, 36);
  const int32_t height = world_i32(source, 40);
  const int32_t source_rowbytes = world_i32(source, 32);
  const int32_t destination_rowbytes = world_i32(destination, 32);
  if (width <= 0 || height <= 0 || width != world_i32(destination, 36) ||
      height != world_i32(destination, 40) || source_rowbytes < width * 16 ||
      destination_rowbytes < width * 16)
    return false;
  const auto* source_pixels =
      static_cast<const std::byte*>(world_pixels(source));
  auto* destination_pixels =
      static_cast<std::byte*>(world_pixels(destination));
  if (!source_pixels || !destination_pixels) return false;
  for (int32_t y = 0; y < height; ++y)
    std::memcpy(
        destination_pixels + static_cast<std::size_t>(y) * destination_rowbytes,
        source_pixels + static_cast<std::size_t>(y) * source_rowbytes,
        static_cast<std::size_t>(width) * 16);
  return true;
}

bool VideoFrameCpuWorlds::copy_pixels_to_ppix(const World& source,
                                              World& destination) const {
  void** ppix{};
  std::memcpy(&ppix, destination.data() + 64, sizeof(ppix));
  if (!ppix || ppix_lock_(ppix) != 0) return false;
  const auto* source_pixels =
      static_cast<const std::byte*>(world_pixels(source));
  auto* destination_pixels = reinterpret_cast<std::byte*>(ppix_pixels_(ppix));
  const int32_t width = world_i32(source, 36);
  const int32_t height = world_i32(source, 40);
  const int32_t source_rowbytes = world_i32(source, 32);
  const int32_t destination_rowbytes = source_rowbytes;
  const bool valid = source_pixels && destination_pixels && width > 0 &&
      height > 0 && source_rowbytes >= width * 16 &&
      destination_rowbytes >= width * 16;
  if (valid)
    for (int32_t y = 0; y < height; ++y)
      std::memcpy(
          destination_pixels +
              static_cast<std::size_t>(y) * destination_rowbytes,
          source_pixels + static_cast<std::size_t>(y) * source_rowbytes,
          static_cast<std::size_t>(width) * 16);
  ppix_unlock_(ppix);
  return valid;
}

bool VideoFrameCpuWorlds::create_cpu(World& world, bool& live, int32_t width,
                                     int32_t height, uint64_t pixel_format) {
  if (!available() || width <= 0 || height <= 0) return false;
  // The constructor's storage is deliberately opaque.  Only the constructor
  // and the const-reference consumer touch it.
  alignas(8) std::array<std::byte, 32> square_par{};
  par_ctor_(square_par.data(), 1, 1);
  world.fill({});
  // DVA's enumerated 128-bit ARGB format (`ARgb`), verified through
  // UncompressedPixelFormatRowBytes as 16 bytes per pixel.
  live = create_(static_cast<uint32_t>(width), static_cast<uint32_t>(height),
                 pixel_format, square_par.data(), world.data());
  if (!live || !world_pixels(world) || world_i32(world, 36) != width ||
      world_i32(world, 40) != height || world_i32(world, 32) < width * 16)
    return false;
  // ColorAndContrast reads PF_LayerDef::platform_ref (+64) as the PPix
  // handle. Build that handle from the VideoFrame memory mapping rather than
  // inventing PPix storage or treating the public pixel pointer as one.
  alignas(8) std::array<std::byte, 24> mapping{};
  get_mapping_(mapping.data(), world.data());
  void** ppix = new_ppix_(mapping.data());
  if (!ppix) return false;
  std::memcpy(world.data() + 64, &ppix, sizeof(ppix));
  // copy_pixels transfers active pixels only. Host row-tail fills do not
  // cover this independently allocated world (input or output).
  memory_fill::unavailable(memory_fill::Padding, "VideoFrame_CPU_world");
  return true;
}

bool VideoFrameCpuWorlds::initialize_gpu_foundation_at_module_root() {
  if (is_gpu_foundation_initialized_()) return true;
  ensure_ptx_at_executable_dir();  // #1072
  initialize_asl_foundation_();
  owns_asl_foundation_ = true;
  std::array<wchar_t, 32768> original_directory{};
  std::array<wchar_t, 32768> module_path{};
  const DWORD original_length = GetCurrentDirectoryW(
      static_cast<DWORD>(original_directory.size()), original_directory.data());
  const DWORD module_length = GetModuleFileNameW(
      GetModuleHandleW(L"GPUFoundation.dll"), module_path.data(),
      static_cast<DWORD>(module_path.size()));
  bool changed_directory = false;
  if (original_length > 0 && original_length < original_directory.size() &&
      module_length > 0 && module_length < module_path.size()) {
    for (DWORD cursor = module_length; cursor > 0; --cursor) {
      if (module_path[cursor - 1] == L'\\' || module_path[cursor - 1] == L'/') {
        module_path[cursor - 1] = L'\0';
        changed_directory = SetCurrentDirectoryW(module_path.data()) != FALSE;
        break;
      }
    }
  }
  if (initialize_gpu_foundation_) {
    initialize_gpu_foundation_(true, true, true, true, true,
                               /*kernel_load_action=*/2);  // #1072
  } else {
    initialize_gpu_foundation_legacy_(true, true, true, true, true,
                                      /*kernel_load_action=*/2,
                                      nullptr, nullptr, nullptr);
  }
  // GF creates and leaves its private CUDA context current. The transport
  // starts from the primary context immediately after this adapter returns;
  // keep the two owners separate by removing GF's context from this thread's
  // stack without destroying it.
  if (const HMODULE cuda = GetModuleHandleW(L"nvcuda.dll")) {
    using CuCtxGetCurrent = int(__stdcall*)(void**);
    using CuCtxPopCurrent = int(__stdcall*)(void**);
    const auto get_current = reinterpret_cast<CuCtxGetCurrent>(
        GetProcAddress(cuda, "cuCtxGetCurrent"));
    const auto pop_current = reinterpret_cast<CuCtxPopCurrent>(
        GetProcAddress(cuda, "cuCtxPopCurrent_v2"));
    void* current{};
    if (get_current && pop_current && get_current(&current) == 0 && current) {
      void* popped{};
      const int32_t pop_error = pop_current(&popped);
      if (pop_error == 0 && popped == current) gf_cuda_context_ = current;
    }
  }
  if (changed_directory)
    SetCurrentDirectoryW(original_directory.data());
  // Kernels are resident in device memory now (full preload above), so the
  // mirrored cubins on disk are no longer needed. Remove them so this worker's
  // stage slot is not left poisoned for the next effect (#1072). The "preload
  // covers every kernel the render dispatches" assumption is validated
  // empirically: the color family renders correctly with the mirror already
  // deleted here (full corpus sweep, #1072). A new gate-matched effect that
  // lazy-faults a kernel not covered by the preload would fail its GPU render;
  // re-verify the sweep when widening the gate, or defer removal to worker exit.
  remove_ptx_at_executable_dir();
  owns_gpu_foundation_ = is_gpu_foundation_initialized_();
  return owns_gpu_foundation_;
}

bool VideoFrameCpuWorlds::create_gpu(World& world, bool& live, int32_t width,
                                     int32_t height, int32_t framework) {
  if (!available() || width <= 0 || height <= 0) return false;
  if (!initialize_gpu_foundation_at_module_root()) return false;
  if (!owns_video_frame_)
    owns_video_frame_ = initialize_video_frame_();
  if (!owns_video_frame_) return false;
  std::shared_ptr<void> device;
  // PF_GPU_Framework uses CUDA=3 and DirectX=4, while GPUFoundation's
  // DeviceFramework uses CUDA=0 and DirectX=3. Passing PF's value through
  // selected the DirectX module manager for a CUDA render, so it searched
  // PTX/HLSL and could never discover the plug-in's CUDA module.
  const int32_t gf_framework =
      framework == 3 ? 0 : framework == 4 ? 3 : framework;
  get_primary_device_(&device, gf_framework);
  if (!device) {
    const int32_t expected_internal_framework =
        framework == 3 ? 0 : framework == 1 ? 1 : framework == 4 ? 3 : -1;
    const uint32_t device_count = get_device_count_();
    for (uint32_t index = 0; index < device_count && !device; ++index) {
      std::shared_ptr<void> candidate_device;
      get_device_(&candidate_device, index);
      if (!candidate_device) continue;
      int32_t candidate_framework{};
      std::memcpy(&candidate_framework,
                  static_cast<const std::byte*>(candidate_device.get()) + 0x74,
                  sizeof(candidate_framework));
      if (candidate_framework == expected_internal_framework)
        device = std::move(candidate_device);
    }
  }
  if (!device) return false;
  alignas(8) std::array<std::byte, 32> square_par{};
  par_ctor_(square_par.data(), 1, 1);
  const std::shared_ptr<const void> no_recycled_memory;
  alignas(8) std::array<std::byte, 24> frame{};
  constexpr uint64_t kDvaArgbFloat = 0x0008213A62675241ULL;
  int32_t create_error{};
  try {
    create_error = create_gpu_frame_with_empty_source(create_gpu_frame_,
        frame.data(), &device, kDvaArgbFloat, static_cast<uint32_t>(width),
        static_cast<uint32_t>(height), square_par.data(), /*field_type=*/0,
        /*origin=*/0, /*render_time=*/0, /*reserved_size_1=*/0,
        /*reserved_size_2=*/0, &no_recycled_memory);
  } catch (const std::exception&) {
    return false;
  } catch (...) {
    return false;
  }
  if (create_error != 0) return false;
  void** ppix = new_ppix_from_frame_(frame.data());
  world.fill({});
  const int32_t init_error = init_gpu_(frame.data(), world.data());
  live = init_error == 0;
  if (live) {
    if (!ppix) ppix = get_gpu_ppix_(world.data());
    std::memcpy(world.data() + 64, &ppix, sizeof(ppix));
  }
  return live && !world_pixels(world) && world_i32(world, 36) == width &&
      world_i32(world, 40) == height;
}

// #1072:copy float32 ARGB rows between a GPU
// frame's CUDA device memory and a CPU buffer inside gf_cuda_context_.
bool VideoFrameCpuWorlds::gpu_memcpy_frame(const World& gpu_world,
                                           void* cpu_buf, int32_t cpu_rowbytes,
                                           int32_t width, int32_t height,
                                           bool to_gpu) {
  if (!cpu_buf || width <= 0 || height <= 0) return false;
  const size_t row = static_cast<size_t>(width) * 16;  // float32 ARGB
  // Fail closed rather than over-read/over-write a malformed world (mirrors
  // copy_pixels' rowbytes check): the per-row payload is `row` bytes on both
  // sides, so a stride shorter than that is a rejected world, not a clamp. The
  // negative check matters because cpu_rowbytes is signed and the offset math
  // below is unsigned: a negative stride cast to size_t would pass a bare
  // `< row` test and then wrap the pointer.
  if (cpu_rowbytes < 0 || static_cast<size_t>(cpu_rowbytes) < row) return false;
  std::array<std::byte, 24> ivf{};
  get_gpu_frame_(ivf.data(), gpu_world.data());
  // KNOWN LEAK (follow-up): GetGPUIVFFromPFEffectWorld returns an owned
  // InterfaceRef<IVideoFrame> (RE of VF::GetGPUIVFFromPFEffectWorld @18001a0c0:
  // it stores AddRef'd pointers into the 24-byte return and the caller's
  // InterfaceRef destructor is what releases them), and the typed query in
  // gpu_frame_device_memory returns AddRef'd sub-interfaces too. This borrows
  // both without releasing, matching the pre-existing get_mapping_ convention.
  // Per-frame (2x: input upload + output copy) it does not accumulate for the
  // one-frame-per-worker render paths validated here, but a resident multi-frame
  // GPU session would leak. A correct fix releases the frame ref AND the sub-
  // interfaces (release_interface_ref handles the 24-byte ref; the sub-interface
  // release ABI needs its own RE) and must be verified with a multi-frame leak
  // test before landing, since a wrong release double-frees.
  void* mapping{};
  std::memcpy(&mapping, ivf.data() + 8, sizeof(mapping));  // slot [8]
  void* dev_ptr{};
  int32_t gpu_rowbytes{};
  if (!gpu_frame_device_memory(mapping, &dev_ptr, &gpu_rowbytes, abi_) ||
      static_cast<size_t>(gpu_rowbytes) < row)
    return false;
  const HMODULE cuda = GetModuleHandleW(L"nvcuda.dll");
  if (!cuda) return false;
  using CuMemcpyHtoD = int(__stdcall*)(unsigned long long, const void*, size_t);
  using CuMemcpyDtoH = int(__stdcall*)(void*, unsigned long long, size_t);
  using CuCtxPushCurrent = int(__stdcall*)(void*);
  using CuCtxPopCurrent = int(__stdcall*)(void**);
  using CuCtxSynchronize = int(__stdcall*)();
  const auto h2d = reinterpret_cast<CuMemcpyHtoD>(GetProcAddress(cuda, "cuMemcpyHtoD_v2"));
  const auto d2h = reinterpret_cast<CuMemcpyDtoH>(GetProcAddress(cuda, "cuMemcpyDtoH_v2"));
  const auto push = reinterpret_cast<CuCtxPushCurrent>(GetProcAddress(cuda, "cuCtxPushCurrent_v2"));
  const auto pop = reinterpret_cast<CuCtxPopCurrent>(GetProcAddress(cuda, "cuCtxPopCurrent_v2"));
  const auto sync = reinterpret_cast<CuCtxSynchronize>(GetProcAddress(cuda, "cuCtxSynchronize"));
  if (!h2d || !d2h || !push || !pop) return false;
  // dev_ptr is only valid inside gf_cuda_context_; refuse to issue the copy
  // against whatever context happens to be current if the push failed, rather
  // than reading/writing the wrong device memory.
  if (!gf_cuda_context_ || push(gf_cuda_context_) != 0) return false;
  // Wait for any pending device work before touching the frame's memory. A
  // Premiere GPU filter launches its CUDA kernel on its own stream, and a
  // plain cuMemcpyDtoH only orders against the default stream, so a download
  // issued right after the plug-in's Render returned would otherwise read the
  // frame before the kernel finished and copy back zeros (issue #1058).
  if (sync) sync();
  bool ok = true;
  for (int32_t y = 0; y < height && ok; ++y) {
    const unsigned long long dev = reinterpret_cast<unsigned long long>(dev_ptr) +
        static_cast<unsigned long long>(y) * gpu_rowbytes;
    auto* cpu = static_cast<std::byte*>(cpu_buf) + static_cast<size_t>(y) * cpu_rowbytes;
    ok = to_gpu ? (h2d(dev, cpu, row) == 0) : (d2h(cpu, dev, row) == 0);
  }
  if (ok && sync) sync();
  // The context we pushed must be the one that comes back off the stack; a
  // mismatch means the stack was corrupted under us, so fail closed.
  void* popped{};
  const bool popped_ok = pop(&popped) == 0 && popped == gf_cuda_context_;
  return ok && popped_ok;
}

template <typename DestinationWorld>
bool VideoFrameCpuWorlds::transfer_gpu_to_cpu(const World& gpu,
                                              DestinationWorld& destination) {
  return gpu_memcpy_frame(gpu, world_pixels(destination),
                          world_i32(destination, 32),
                          world_i32(destination, 36),
                          world_i32(destination, 40),
                          /*to_gpu=*/false);
}

bool VideoFrameCpuWorlds::verify_create_gpu_frame_source_ref() {
  struct Probe { bool valid{}; } probe;
  const auto fake_create = +[](void* output, const void*, uint64_t,
                               uint32_t width, uint32_t height, const void*,
                               int32_t, uint64_t, uint64_t, uint64_t, uint64_t,
                               const void* recycled_memory,
                               const void* source_frame) -> int32_t {
    auto& observed = *static_cast<Probe*>(output);
    const std::array<std::byte, 24> zero_ref{};
    observed.valid = width == 256 && height == 144 && source_frame &&
        source_frame != recycled_memory &&
        reinterpret_cast<uintptr_t>(source_frame) % alignof(void*) == 0 &&
        std::memcmp(source_frame, zero_ref.data(), zero_ref.size()) == 0;
    return observed.valid ? 0 : -1;
  };
  const std::shared_ptr<const void> no_recycled_memory;
  return create_gpu_frame_with_empty_source(
             fake_create, &probe, nullptr, uint64_t{0}, uint32_t{256},
             uint32_t{144}, nullptr, int32_t{0}, uint64_t{0}, uint64_t{0},
             uint64_t{0}, uint64_t{0}, &no_recycled_memory) == 0 &&
         probe.valid;
}

bool VideoFrameCpuWorlds::verify_memory_fill_boundary() {
  // Substitute only external VF exports. Exercise the same create/copy/accessor
  // path used to hand CPU SmartFX its worlds, without loading Adobe DLLs.
  static int live_allocations;
  live_allocations = 0;
  std::array<unsigned char, 96> source_pixels{};
  if (!output_coverage::seed(source_pixels.data(), source_pixels.size(), 2, 2, 48, 16))
    return false; // Host transport already has applied events when selected.
  const auto original_source = source_pixels;
  const auto padding_before = memory_fill::unsupported[memory_fill::Padding];
  const auto output_before = memory_fill::unsupported[memory_fill::Output];
  HostWorld source{};
  if (!render::prepare_world_layout(source, {16, 2, 2, 48}, source_pixels.data()))
    return false;
  bool ok = true;
  {
    VideoFrameCpuWorlds adapter;
    adapter.resolved_ = adapter.available_ = true;
    adapter.par_ctor_ = +[](void* p, uint32_t, uint32_t) -> void* { return p; };
    adapter.create_ = +[](uint32_t width, uint32_t height, uint64_t,
                          const void*, void* raw) -> bool {
      if (width != 2 || height != 2) return false;
      auto* data = new unsigned char[96];
      std::memset(data, 0xa6, 96);
      auto* world = static_cast<std::byte*>(raw);
      const int32_t rowbytes = 48;
      std::memcpy(world + 24, &data, sizeof(data));
      std::memcpy(world + 32, &rowbytes, 4);
      std::memcpy(world + 36, &width, 4);
      std::memcpy(world + 40, &height, 4);
      ++live_allocations;
      return true;
    };
    adapter.dispose_ = +[](void* raw) {
      unsigned char* data{};
      std::memcpy(&data, static_cast<std::byte*>(raw) + 24, sizeof(data));
      delete[] data;
      --live_allocations;
    };
    adapter.get_mapping_ = +[](void* mapping, void*) -> void* { return mapping; };
    adapter.new_ppix_ = +[](void*) -> void** { static void* token{}; return &token; };
    ok = adapter.create_input(2, 2, source, false, 0) &&
        adapter.create_output(2, 2, false, 0);
    if (ok) {
      const auto* input = static_cast<const unsigned char*>(world_pixels(adapter.input()));
      const auto* output = static_cast<const unsigned char*>(world_pixels(adapter.output()));
      ok = input != source_pixels.data() && output != source_pixels.data() && input != output;
      for (int y = 0; y < 2; ++y) for (int x = 0; x < 48; ++x)
        ok = ok && input[y * 48 + x] == (x < 32 ? source_pixels[y * 48 + x] : 0xa6)
            && output[y * 48 + x] == 0xa6;
    }
  }
  ok = ok && live_allocations == 0 && source_pixels == original_source;
  ok = ok && memory_fill::unsupported[memory_fill::Padding] == padding_before +
      (memory_fill::selected(memory_fill::Padding) ? 2 : 0);
  ok = ok && memory_fill::unsupported[memory_fill::Output] == output_before +
      (memory_fill::selected(memory_fill::Output) ? 1 : 0);
  // Partial host-buffer fills must not leave the scope classified as applied.
  const auto report = memory_fill::report();
  for (auto scope : {memory_fill::Padding, memory_fill::Output}) {
    if (memory_fill::selected(scope))
      ok = ok && report.find(std::string("\"") + memory_fill::names[scope] +
          "\":{\"selected\":true,\"status\":\"unsupported\"") != std::string::npos;
  }
  return ok;
}

bool VideoFrameCpuWorlds::verify_runtime_abi_core() {
  // Exercise the same paired export selection and typed mapping query used by
  // the worker. Mismatched DVA/GF generations must fail closed.
  const FARPROC present = reinterpret_cast<FARPROC>(
      &VideoFrameCpuWorlds::verify_runtime_abi_core);
  if (select_video_frame_runtime_abi(present, present, present, present, true) !=
          VideoFrameRuntimeAbi::current ||
      select_video_frame_runtime_abi(nullptr, present, nullptr, present, true) !=
          VideoFrameRuntimeAbi::legacy ||
      select_video_frame_runtime_abi(present, nullptr, nullptr, present, true) !=
          VideoFrameRuntimeAbi::unavailable ||
      select_video_frame_runtime_abi(nullptr, present, present, nullptr, true) !=
          VideoFrameRuntimeAbi::unavailable ||
      // AE 2024 has the legacy GF/DVA pair, but only void VF::Initialize.
      select_video_frame_runtime_abi(nullptr, present, nullptr, present, false) !=
          VideoFrameRuntimeAbi::unavailable)
    return false;

  struct MappingProbe {
    void* (**vtable)(void*, const VideoFrameTypedQuery*);
    int legacy_calls{};
    int current_calls{};
    bool valid_query{true};
  } probe;
  using QueryFn = void* (*)(void*, const VideoFrameTypedQuery*);
  QueryFn vtable[2] = {
      +[](void* raw, const VideoFrameTypedQuery* query) -> void* {
        auto& state = *static_cast<MappingProbe*>(raw);
        ++state.legacy_calls;
        state.valid_query &= query && query->len == 30 &&
            std::strcmp(query->name, "VF::IGPUVideoFrameMemoryAccess>(void)") == 0;
        return raw;
      },
      +[](void* raw, const VideoFrameTypedQuery* query) -> void* {
        auto& state = *static_cast<MappingProbe*>(raw);
        ++state.current_calls;
        state.valid_query &= query && query->len == 34 &&
            std::strcmp(query->name, "VF::IVideoFrame2DPixelMemoryAccess>(void)") == 0;
        return raw;
      },
  };
  probe.vtable = vtable;
  if (query_video_frame_mapping(&probe,
          "VF::IGPUVideoFrameMemoryAccess>(void)", 30,
          VideoFrameRuntimeAbi::legacy) != &probe ||
      query_video_frame_mapping(&probe,
          "VF::IVideoFrame2DPixelMemoryAccess>(void)", 34,
          VideoFrameRuntimeAbi::current) != &probe ||
      query_video_frame_mapping(&probe, "unused", 0,
          VideoFrameRuntimeAbi::unavailable) != nullptr)
    return false;
  return probe.valid_query && probe.legacy_calls == 1 &&
      probe.current_calls == 1 &&
      VideoFrameCpuWorlds::verify_create_gpu_frame_source_ref();
}

}  // namespace aexcompat::worker_runtime::smart_dispatch
