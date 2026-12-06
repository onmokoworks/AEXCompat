#include "worker_smart_pr_gpu_host.hpp"

#include "generated/aex_abi_contract.hpp"
#include "gpu_memory_world_transport.hpp"
#include "premiere_gpu_filter_abi.hpp"
#include "render_pixel_transport.hpp"
#include "render_subsystem.h"
#include "worker_active_plugin_context.hpp"
#include "worker_output_coverage.hpp"
#include "worker_parameter_runtime.hpp"
#include "worker_smart_setup.hpp"

#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <fstream>
#include <iostream>
#include <memory>
#include <string>
#include <utility>
#include <vector>
#include <windows.h>

namespace abi_contract = aexcompat::abi::x86_64_windows;

// ===========================================================================
// Premiere GPU-filter host (issue #1058)
//
// The VR / Immersive effect family (VRGaussianBlur, ...) are GPU-only Premiere
// GPU filters. Their AE SmartFX CPU path only draws a "requires GPU" warning
// and returns 512, so the only way to render them is to drive their private
// `xGPUFilterEntry` export exactly as Premiere / AE's bridge does: hand the
// plug-in a `piSuites` host plus the Premiere GPU suites, then call
// CreateInstance / Render / DisposeInstance. Input/output frames are the GPU
// VideoFrame PPix handles VideoFrameCpuWorlds already builds for #1158; the
// plug-in reads their device memory through VF::GetPPixHandFrameMapping, the
// same path the PF SmartFX GPU route uses.
// ===========================================================================
namespace aexcompat::worker_runtime::smart_dispatch::pr_host {
namespace {

namespace abi = ::aexcompat::worker_runtime::pr_gpu;
namespace params_rt = ::aexcompat::worker_runtime::parameters;
using World = VideoFrameCpuWorlds::World;

template <typename T>
T read_world(const aexcompat::world_safety::EffectWorldStorage& world,
             std::size_t offset) {
  T value{};
  std::memcpy(&value, world.layer_def.data() + offset, sizeof(value));
  return value;
}

struct FrameRecord {
  World world{};
  bool live{};
  int32_t width{};
  int32_t height{};
  abi::PrPixelFormat format{abi::kPrPixelFormat_GPU_BGRA_4444_32f};
  // True for a frame the plug-in allocated through CreateGPUPPix. A Premiere GPU
  // filter renders into a frame it creates itself and hands back through
  // outFrame; it does not touch a host-provided destination. That returned frame
  // is what the host must read (issue #1058).
  bool plugin_created{};
  // Set when the plug-in released the frame through PPixSuite::Dispose. The
  // actual free is deferred to the HostContext destructor (the released frame
  // may still be the render output the host has not read yet), but recording the
  // release keeps handle ownership fail-closed: a second Dispose of the same
  // handle, or a Dispose of a handle this host never issued, is rejected.
  bool dispose_requested{};
};

struct HostContext {
  VideoFrameCpuWorlds* frames{};
  std::vector<std::unique_ptr<FrameRecord>> gpu_frames;
  const params_rt::State* param_state{};
  int32_t node_id{};
  int32_t width{};
  int32_t height{};
  void* cuda_context{};
  std::vector<char*> scratch;

  ~HostContext() {
    // Every GPU frame the render allocated - host input/output and each frame
    // the plug-in created through CreateGPUPPix - is freed exactly once here,
    // since PPixSuite::Dispose only defers. A plug-in that allocates frames in a
    // loop therefore holds them all until the render ends rather than freeing a
    // disposed frame immediately; peak device memory is bounded by the worker's
    // kill-on-close Job Object memory limit, which contains a runaway allocator
    // (issue #1058 follow-up if a legitimate effect ever needs a per-render cap).
    for (auto& record : gpu_frames)
      if (record && record->live) frames->pr_dispose(record->world, record->live);
    for (char* pointer : scratch) std::free(pointer);
  }
};

// Suite methods are stateless and reach the active render through this pointer,
// set for the duration of one run_pr_gpu_filter() call on the render thread.
thread_local HostContext* g_ctx{};

bool frame_extent_matches_world(const FrameRecord& record) {
  if (!g_ctx || !g_ctx->frames || record.width <= 0 || record.height <= 0)
    return false;
  int32_t world_width{};
  int32_t world_height{};
  g_ctx->frames->pr_world_dims(record.world, world_width, world_height);
  return record.width == world_width && record.height == world_height;
}

FrameRecord* find_frame(abi::PPixHand ppix) {
  if (!g_ctx || !ppix) return nullptr;
  for (auto& record : g_ctx->gpu_frames)
    if (record->live && frame_extent_matches_world(*record) &&
        g_ctx->frames->pr_ppix(record->world) == static_cast<void*>(ppix))
      return record.get();
  return nullptr;
}

// ---- GPU Device Suite -----------------------------------------------------
abi::prSuiteError GPUDev_GetDeviceCount(abi::csSDK_uint32* out) {
  if (out) *out = 1;
  return abi::kSuiteError_NoError;
}
abi::prSuiteError GPUDev_GetDeviceInfo(abi::csSDK_uint32, abi::csSDK_uint32,
                                       abi::PrGPUDeviceInfo* out) {
  if (!out) return -1;
  std::memset(out, 0, sizeof(*out));
  out->outDeviceFramework = 0;  // CUDA
  out->outMeetsMinReq = 1;
  out->outContextHandle = g_ctx ? g_ctx->cuda_context : nullptr;
  return abi::kSuiteError_NoError;
}
abi::prSuiteError GPUDev_CreateGPUPPix(abi::csSDK_uint32, abi::PrPixelFormat fmt,
                                       int32_t w, int32_t h, int32_t, int32_t,
                                       abi::prFieldType, abi::PPixHand* out) {
  if (!out || !g_ctx || w <= 0 || h <= 0) return -1;
  auto record = std::make_unique<FrameRecord>();
  record->width = w;
  record->height = h;
  record->format = fmt;
  if (!g_ctx->frames->pr_make_gpu_ppix(record->world, record->live, w, h))
    return -1;
  if (!frame_extent_matches_world(*record)) {
    g_ctx->frames->pr_dispose(record->world, record->live);
    return -1;
  }
  // CreateGPUVideoFrame receives a distinct empty 24-byte source InterfaceRef,
  // so it cannot treat the adjacent host height as a reference count (#1201).
  record->plugin_created = true;
  *out = reinterpret_cast<abi::PPixHand>(g_ctx->frames->pr_ppix(record->world));
  g_ctx->gpu_frames.push_back(std::move(record));
  return abi::kSuiteError_NoError;
}
abi::prSuiteError GPUDev_GetGPUPPixData(abi::PPixHand ppix, void** out) {
  FrameRecord* record = find_frame(ppix);
  if (!record || !out) return -1;
  *out = g_ctx->frames->pr_gpu_device_ptr(record->world);
  return *out ? abi::kSuiteError_NoError : -1;
}
abi::prSuiteError GPUDev_GetGPUPPixDeviceIndex(abi::PPixHand,
                                               abi::csSDK_uint32* out) {
  if (out) *out = 0;
  return abi::kSuiteError_NoError;
}
abi::prSuiteError GPUDev_GetGPUPPixSize(abi::PPixHand ppix, size_t* out) {
  FrameRecord* record = find_frame(ppix);
  if (!record || !out) return -1;
  *out = static_cast<size_t>(record->width) * record->height * 16;
  return abi::kSuiteError_NoError;
}

// ---- PPix Suite / PPix2 Suite ---------------------------------------------
abi::prSuiteError PPix_Dispose(abi::PPixHand ppix) {
  // A Premiere GPU filter calls Dispose on the frame it returns through outFrame
  // as a reference release, expecting the host to still hold its own reference.
  // This host does not reference-count frames, so freeing here would destroy the
  // rendered output before it is read back; the free is deferred to the
  // HostContext destructor (issue #1058). Ownership stays fail-closed though: a
  // Dispose of a handle this host never issued, or a second Dispose of the same
  // handle, is rejected rather than silently accepted.
  FrameRecord* record = find_frame(ppix);
  if (!record || record->dispose_requested) return -1;
  record->dispose_requested = true;
  return abi::kSuiteError_NoError;
}
abi::prSuiteError PPix_GetBounds(abi::PPixHand ppix, abi::prRect* out) {
  FrameRecord* record = find_frame(ppix);
  if (!record || !out) return -1;
  *out = {0, 0, record->width, record->height};
  return abi::kSuiteError_NoError;
}
abi::prSuiteError PPix_GetRowBytes(abi::PPixHand ppix, abi::csSDK_int32* out) {
  FrameRecord* record = find_frame(ppix);
  if (!record || !out) return -1;
  *out = record->width * 16;
  return abi::kSuiteError_NoError;
}
abi::prSuiteError PPix_GetPixelAspectRatio(abi::PPixHand, abi::csSDK_uint32* num,
                                           abi::csSDK_uint32* den) {
  if (num) *num = 1;
  if (den) *den = 1;
  return abi::kSuiteError_NoError;
}
abi::prSuiteError PPix_GetPixelFormat(abi::PPixHand ppix,
                                      abi::PrPixelFormat* out) {
  FrameRecord* record = find_frame(ppix);
  if (!record || !out) return -1;
  *out = record->format;
  return abi::kSuiteError_NoError;
}
abi::prSuiteError PPix2_GetSize(abi::PPixHand ppix, size_t* out) {
  return GPUDev_GetGPUPPixSize(ppix, out);
}
abi::prSuiteError PPix2_GetOrigin(abi::PPixHand, abi::csSDK_int32* x,
                                  abi::csSDK_int32* y) {
  if (x) *x = 0;
  if (y) *y = 0;
  return abi::kSuiteError_NoError;
}
abi::prSuiteError PPix2_GetFieldOrder(abi::PPixHand, abi::prFieldType* out) {
  if (out) *out = 0;  // progressive
  return abi::kSuiteError_NoError;
}

// ---- Video Segment Suite: GetParam bridges to the worker's param records ---
abi::prSuiteError VS_GetNodeProperty(abi::csSDK_int32, const char*,
                                     abi::PrMemoryPtr* out) {
  // Failing this is intentional: the plug-in falls back to reading its blur
  // amount through GetParam (observed in VRGaussianBlur::Render) when the
  // "EffectNode::RuntimeInstanceID" property lookup fails, which is the value
  // path this host actually serves.
  if (out) *out = nullptr;
  return -1;
}
abi::prSuiteError VS_GetParamCount(abi::csSDK_int32, abi::csSDK_int32* out) {
  if (!out || !g_ctx || !g_ctx->param_state) return -1;
  *out = static_cast<abi::csSDK_int32>(g_ctx->param_state->records.size());
  return abi::kSuiteError_NoError;
}
abi::prSuiteError VS_GetParam(abi::csSDK_int32, abi::csSDK_int32 index,
                              abi::PrTime, abi::PrParam* out) {
  if (!out || !g_ctx || !g_ctx->param_state) return -1;
  std::memset(out, 0, sizeof(*out));
  const auto& records = g_ctx->param_state->records;
  // Suite param index i addresses the effect's i-th real parameter (the input
  // layer is not a node param), i.e. worker records[i].
  if (index < 0 || static_cast<std::size_t>(index) >= records.size()) return -1;
  const auto& record = records[static_cast<std::size_t>(index)];
  const double value = record.has_current ? record.current_value
                                          : record.default_value;
  switch (record.type) {
    case 4:  // PF_Param_CHECKBOX
      out->mType = abi::kPrParamType_Bool;
      out->mBool = value != 0.0 ? 1 : 0;
      return abi::kSuiteError_NoError;
    case 7: {  // PF_Param_POPUP
      // PF stores popup selections 1-based; the Premiere VideoSegment convention
      // these VR effects read against is 0-based. Delivering the raw PF value
      // shifts every menu by one - for VRColorGradient that lands the default
      // "Blending Mode" (PF 2 = "Normal") on the plug-in's 0-based index 2,
      // which is the "(-" separator entry in its BlendingModeList, disabling the
      // blend and reading back as an exact input passthrough (issue #1206).
      // Convert to 0-based; a valid PF popup value is >= 1.
      out->mType = abi::kPrParamType_Int32;
      const int32_t pf_value = static_cast<int32_t>(value);
      out->mInt32 = pf_value > 0 ? pf_value - 1 : 0;
      return abi::kSuiteError_NoError;
    }
    case 5: {  // PF_Param_COLOR
      // The VR effects read the color out of the PrParam value union as three
      // 16-bit little-endian channels R,G,B (bytes +1/+3/+5 from the union
      // start), each divided by 255 - i.e. they take the high byte of each
      // 16-bit channel as the 8-bit value (observed in VRColorGradient::Render
      // FUN_180007f10: R=uStack_330>>8&0xff, G=uStack_330>>0x18, B=uStack_32c>>8
      // &0xff). Deliver the discovered 8-bit color in each channel's high byte.
      out->mType = abi::kPrParamType_Int64;
      const auto& color =
          record.has_current ? record.current_color : record.default_color;
      std::array<uint8_t, 8> packed{};
      packed[1] = color[1];  // R high byte (record color is ARGB: [1]=R)
      packed[3] = color[2];  // G high byte
      packed[5] = color[3];  // B high byte
      std::memcpy(&out->mInt64, packed.data(), packed.size());
      return abi::kSuiteError_NoError;
    }
    case 6:   // PF_Param_POINT
    case 18: {  // PF_Param_POINT_3D
      // Discovery stores a POINT default as a percentage of the layer (SDK
      // PF_PointDef x_dephault, 0..100). The Premiere VideoSegment convention
      // these VR effects read against is a 0..1 fraction of the frame with the
      // frame center at 0.5 (VRColorGradient's point->direction math uses a
      // hard-coded center of {0.5, 0.5}: FUN_1800103e0). Delivering the raw
      // percentage placed every point ~100x outside the frame, collapsing the
      // per-point view directions and corrupting the gradient. Convert to the
      // 0..1 fraction.
      out->mType = abi::kPrParamType_Point;
      const auto& components =
          record.has_current ? record.current_components : record.default_components;
      out->mPoint.x = record.component_count > 0 ? components[0] / 100.0 : 0.0;
      out->mPoint.y = record.component_count > 1 ? components[1] / 100.0 : 0.0;
      return abi::kSuiteError_NoError;
    }
    case 1:   // PF_Param_SLIDER
    case 2:   // PF_Param_FIX_SLIDER
    case 3:   // PF_Param_ANGLE (worker stores the decoded value)
    case 10:  // PF_Param_FLOAT_SLIDER
    default:
      out->mType = abi::kPrParamType_Float64;
      out->mFloat64 = value;
      return abi::kSuiteError_NoError;
  }
}

// Video Segment node-graph walk (PrGPUFilterBase_VR::GetMediaDimensions). This
// host has no Premiere node graph, so the owner-node query returns "no node":
// the plug-in's walk then terminates on its first iteration and falls back to
// SequenceInfoSuite::GetFrameRect for the frame dimensions (observed in
// VRGaussianBlur::Initialize).
abi::prSuiteError VS_AcquireOperatorOwnerNodeID(abi::csSDK_int32,
                                                abi::csSDK_int32* out) {
  if (out) *out = 0;
  return abi::kSuiteError_NoError;
}
abi::prSuiteError VS_AcquireInputNodeID(abi::csSDK_int32, abi::csSDK_int32,
                                        abi::PrTime*, abi::csSDK_int32* out) {
  if (out) *out = 0;
  return abi::kSuiteError_NoError;
}
abi::prSuiteError VS_ReleaseVideoNodeID(abi::csSDK_int32) {
  return abi::kSuiteError_NoError;
}
abi::prSuiteError VS_GetNodeInfo(abi::csSDK_int32, char* outType,
                                 void* /*outHash*/, abi::csSDK_int32* outFlags) {
  if (outType) outType[0] = '\0';
  if (outFlags) *outFlags = 0;
  return abi::kSuiteError_NoError;
}

// ---- Memory Manager Suite (only the pointer helpers are ever driven) -------
abi::PrMemoryPtr MM_NewPtrClear(abi::csSDK_uint32 bytes) {
  void* pointer = std::calloc(bytes ? bytes : 1, 1);
  if (pointer && g_ctx) g_ctx->scratch.push_back(static_cast<char*>(pointer));
  return static_cast<abi::PrMemoryPtr>(pointer);
}
abi::PrMemoryPtr MM_NewPtr(abi::csSDK_uint32 bytes) {
  return MM_NewPtrClear(bytes);
}
void MM_PrDisposePtr(abi::PrMemoryPtr pointer) {
  if (!pointer || !g_ctx) return;
  auto& scratch = g_ctx->scratch;
  for (auto it = scratch.begin(); it != scratch.end(); ++it)
    if (*it == pointer) {
      std::free(pointer);
      scratch.erase(it);
      return;
    }
}

// ---- Sequence Info Suite ---------------------------------------------------
abi::prSuiteError SI_GetFrameRect(abi::PrTimelineID, abi::prRect* out) {
  if (!out || !g_ctx) return -1;
  *out = {0, 0, g_ctx->width, g_ctx->height};
  return abi::kSuiteError_NoError;
}
// Report a flat (non-VR) projection so a VR effect renders as an ordinary 2D
// layer rather than warping to an equirectangular sphere.
abi::prSuiteError SI_GetImmersiveVideoVRConfiguration(abi::PrTimelineID,
    int32_t* proj, int32_t* layout, abi::csSDK_uint32* h, abi::csSDK_uint32* v) {
  if (proj) *proj = 0;
  if (layout) *layout = 0;
  if (h) *h = 360;
  if (v) *v = 180;
  return abi::kSuiteError_NoError;
}

// Static suite tables. Any slot a plug-in reaches that this host does not
// serve stays null: that surfaces as a diagnosable crash, never a silent wrong
// pixel (the fail-closed stance in CLAUDE.md).
abi::PrSDKGPUDeviceSuite g_gpu_device_suite{};
abi::PrSDKPPixSuite g_ppix_suite{};
abi::PrSDKPPix2Suite g_ppix2_suite{};
abi::PrSDKVideoSegmentSuite g_video_segment_suite{};
abi::PrSDKMemoryManagerSuite g_memory_suite{};
abi::PrSDKSequenceInfoSuite g_sequence_info_suite{};
// Acquired-but-unused-by-the-effects-in-scope tables (null slots).
struct EmptySuite { void* slots[32]{}; };
EmptySuite g_gpu_image_processing_suite{};
EmptySuite g_transition_suite{};
EmptySuite g_opaque_effect_data_suite{};

bool g_suite_tables_ready{};
void ensure_suite_tables() {
  if (g_suite_tables_ready) return;
  g_gpu_device_suite.GetDeviceCount = &GPUDev_GetDeviceCount;
  g_gpu_device_suite.GetDeviceInfo = &GPUDev_GetDeviceInfo;
  g_gpu_device_suite.CreateGPUPPix = &GPUDev_CreateGPUPPix;
  g_gpu_device_suite.GetGPUPPixData = &GPUDev_GetGPUPPixData;
  g_gpu_device_suite.GetGPUPPixDeviceIndex = &GPUDev_GetGPUPPixDeviceIndex;
  g_gpu_device_suite.GetGPUPPixSize = &GPUDev_GetGPUPPixSize;

  g_ppix_suite.Dispose = &PPix_Dispose;
  g_ppix_suite.GetBounds = &PPix_GetBounds;
  g_ppix_suite.GetRowBytes = &PPix_GetRowBytes;
  g_ppix_suite.GetPixelAspectRatio = &PPix_GetPixelAspectRatio;
  g_ppix_suite.GetPixelFormat = &PPix_GetPixelFormat;

  g_ppix2_suite.GetSize = &PPix2_GetSize;
  g_ppix2_suite.GetOrigin = &PPix2_GetOrigin;
  g_ppix2_suite.GetFieldOrder = &PPix2_GetFieldOrder;

  g_video_segment_suite.slot8_ReleaseVideoNodeID =
      reinterpret_cast<void*>(&VS_ReleaseVideoNodeID);
  g_video_segment_suite.slot9_GetNodeInfo =
      reinterpret_cast<void*>(&VS_GetNodeInfo);
  g_video_segment_suite.slot11_AcquireInputNodeID =
      reinterpret_cast<void*>(&VS_AcquireInputNodeID);
  g_video_segment_suite.GetNodeProperty = &VS_GetNodeProperty;
  g_video_segment_suite.GetParamCount = &VS_GetParamCount;
  g_video_segment_suite.GetParam = &VS_GetParam;
  // idx 26 (+0xd0) AcquireOperatorOwnerNodeID: tail[8] past GetParam (idx 17).
  g_video_segment_suite.tail[8] =
      reinterpret_cast<void*>(&VS_AcquireOperatorOwnerNodeID);

  g_sequence_info_suite.slot0_GetFrameRect =
      reinterpret_cast<void*>(&SI_GetFrameRect);

  g_memory_suite.NewPtrClear = &MM_NewPtrClear;
  g_memory_suite.NewPtr = &MM_NewPtr;
  g_memory_suite.PrDisposePtr = &MM_PrDisposePtr;

  g_sequence_info_suite.GetImmersiveVideoVRConfiguration =
      &SI_GetImmersiveVideoVRConfiguration;
  g_suite_tables_ready = true;
}

bool name_is(const char* a, const char* b) {
  return a && b && std::strcmp(a, b) == 0;
}
abi::prSuiteError SP_AcquireSuite(const char* name, int32_t, const void** out) {
  if (!out) return -1;
  *out = nullptr;
  if (name_is(name, abi::kGPUDeviceSuite)) *out = &g_gpu_device_suite;
  else if (name_is(name, abi::kPPixSuite)) *out = &g_ppix_suite;
  else if (name_is(name, abi::kPPix2Suite)) *out = &g_ppix2_suite;
  else if (name_is(name, abi::kVideoSegmentSuite)) *out = &g_video_segment_suite;
  else if (name_is(name, abi::kMemoryManagerSuite)) *out = &g_memory_suite;
  else if (name_is(name, abi::kSequenceInfoSuite)) *out = &g_sequence_info_suite;
  else if (name_is(name, abi::kGPUImageProcessingSuite))
    *out = &g_gpu_image_processing_suite;
  else if (name_is(name, abi::kTransitionSuite)) *out = &g_transition_suite;
  else if (name_is(name, abi::kOpaqueEffectDataSuite))
    *out = &g_opaque_effect_data_suite;
  return *out ? abi::kSuiteError_NoError : -1;
}
abi::prSuiteError SP_ReleaseSuite(const char*, int32_t) {
  return abi::kSuiteError_NoError;
}
abi::SPBasicSuite g_sp_basic{&SP_AcquireSuite, &SP_ReleaseSuite, nullptr,
                             nullptr, nullptr, nullptr, nullptr};
abi::SPBasicSuite* get_sp_basic() { return &g_sp_basic; }
abi::PlugUtilFuncs g_util_funcs{nullptr, nullptr, nullptr,       nullptr,
                                nullptr, nullptr, nullptr,       &get_sp_basic,
                                nullptr};

// The plug-in's own GPU compute (CUDA kernel launch, GF device work) runs
// outside the PF selector dispatch's SEH guard, so wrap the filter lifecycle
// calls here: a crash inside the plug-in is contained (the render declines and
// falls through) instead of taking the worker down, and its faulting address is
// recorded for diagnosis. Kept in its own POD-only function because __try/__except
// cannot share a frame with C++ objects that need unwinding.
struct PrRenderCrash {
  uint32_t code{};
  void* address{};
  void* access{};
  bool crashed{};
  // A C++ exception that escaped the plug-in call. Caught at a C++ boundary
  // inside the SEH leaf (the selector dispatch's invoke_audited_effect_call_seh
  // shape) so the exception object is destroyed and the trace tells a throw
  // apart from a fault; either one declines the route.
  bool cpp_exception{};
};
bool pr_faulted(const PrRenderCrash& crash) {
  return crash.crashed || crash.cpp_exception;
}
void report_pr_fault(const char* phase, const PrRenderCrash& crash,
                     HMODULE module) {
  if (crash.cpp_exception) {
    std::cerr << "stage:pr_gpu_crash phase=" << phase
              << " kind=cpp_exception base=" << static_cast<void*>(module)
              << "\n" << std::flush;
    return;
  }
  std::cerr << "stage:pr_gpu_crash phase=" << phase << " kind=seh code="
            << std::hex << crash.code << " addr=" << crash.address
            << " access=" << crash.access << std::dec
            << " base=" << static_cast<void*>(module) << "\n"
            << std::flush;
}
abi::prSuiteError entry_cpp_boundary(abi::PrGPUFilterEntryFn entry,
                                     abi::csSDK_uint32 version,
                                     abi::csSDK_int32* index,
                                     abi::prBool in_startup,
                                     abi::piSuites* suites,
                                     abi::PrGPUFilter* filter,
                                     abi::PrGPUFilterInfo* info,
                                     PrRenderCrash* crash) {
  try {
    return entry(version, index, in_startup, suites, filter, info);
  } catch (...) {
    crash->cpp_exception = true;
    return -1;
  }
}
abi::prSuiteError create_instance_cpp_boundary(abi::PrGPUFilter* filter,
                                               abi::PrGPUFilterInstance* instance,
                                               PrRenderCrash* crash) {
  try {
    return filter->CreateInstance(instance);
  } catch (...) {
    crash->cpp_exception = true;
    return -1;
  }
}
abi::prSuiteError dispose_instance_cpp_boundary(abi::PrGPUFilter* filter,
                                                abi::PrGPUFilterInstance* instance,
                                                PrRenderCrash* crash) {
  try {
    return filter->DisposeInstance(instance);
  } catch (...) {
    crash->cpp_exception = true;
    return -1;
  }
}
abi::prSuiteError render_cpp_boundary(
    abi::PrGPUFilter* filter, abi::PrGPUFilterInstance* instance,
    const abi::PrGPUFilterRenderParams* render_params,
    const abi::PPixHand* in_frames, abi::PPixHand* out_frame,
    PrRenderCrash* crash) {
  try {
    return filter->Render(instance, render_params, in_frames, 1, out_frame);
  } catch (...) {
    crash->cpp_exception = true;
    return -1;
  }
}
LONG pr_seh_filter(uint32_t code, _EXCEPTION_POINTERS* info, PrRenderCrash* crash) {
  crash->code = code;
  crash->address = info ? info->ExceptionRecord->ExceptionAddress : nullptr;
  crash->access =
      (info && info->ExceptionRecord->NumberParameters >= 2)
          ? reinterpret_cast<void*>(info->ExceptionRecord->ExceptionInformation[1])
          : nullptr;
  crash->crashed = true;
  return EXCEPTION_EXECUTE_HANDLER;
}
// The plug-in's xGPUFilterEntry startup/shutdown runs plug-in code too (its
// static filter registration and GF device lookups), so it gets the same
// containment as CreateInstance / Render: a crash there declines the route
// with its fault site on stderr instead of taking the worker down.
abi::prSuiteError guarded_entry(abi::PrGPUFilterEntryFn entry,
                                abi::csSDK_uint32 version, abi::csSDK_int32* index,
                                abi::prBool in_startup,
                                abi::piSuites* suites, abi::PrGPUFilter* filter,
                                abi::PrGPUFilterInfo* info, PrRenderCrash* crash) {
  __try {
    return entry_cpp_boundary(entry, version, index, in_startup, suites, filter,
                              info, crash);
  } __except (pr_seh_filter(GetExceptionCode(), GetExceptionInformation(),
                            crash)) {
    return -1;
  }
}
abi::prSuiteError guarded_create_instance(abi::PrGPUFilter* filter,
                                          abi::PrGPUFilterInstance* instance,
                                          PrRenderCrash* crash) {
  __try {
    return create_instance_cpp_boundary(filter, instance, crash);
  } __except (pr_seh_filter(GetExceptionCode(), GetExceptionInformation(),
                            crash)) {
    return -1;
  }
}
abi::prSuiteError guarded_dispose_instance(abi::PrGPUFilter* filter,
                                           abi::PrGPUFilterInstance* instance,
                                           PrRenderCrash* crash) {
  __try {
    return dispose_instance_cpp_boundary(filter, instance, crash);
  } __except (pr_seh_filter(GetExceptionCode(), GetExceptionInformation(),
                            crash)) {
    return -1;
  }
}
abi::prSuiteError guarded_render(abi::PrGPUFilter* filter,
                                 abi::PrGPUFilterInstance* instance,
                                 const abi::PrGPUFilterRenderParams* render_params,
                                 const abi::PPixHand* in_frames,
                                 abi::PPixHand* out_frame, PrRenderCrash* crash) {
  __try {
    return render_cpp_boundary(filter, instance, render_params, in_frames,
                               out_frame, crash);
  } __except (pr_seh_filter(GetExceptionCode(), GetExceptionInformation(),
                            crash)) {
    return -1;
  }
}

// A Premiere GPU filter gates its whole GPU render on MF::IsGPUAccelerationAvailable():
// when it returns false the plug-in takes a path that uses a null device and
// crashes (observed in VRGaussianBlur::Render, faulting on null+0x40 in the GPU
// scratch allocation). In a full Premiere/AE host that flag is set by the
// application's Mercury-GPU enable; this worker stands up the same GPU stack
// (GPUFoundation + CUDA, and GF::Detail::GetDevice returns a live device here)
// but never runs that app-level enable, so the flag reads false. Since the host
// genuinely provides GPU acceleration, redirect the plug-in's own import of that
// query to a stub that reports true, so it takes its normal device path.
bool pr_gpu_available_stub() { return true; }

void force_gpu_acceleration_available(HMODULE module) {
  auto* base = reinterpret_cast<std::byte*>(module);
  const auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(base);
  if (dos->e_magic != IMAGE_DOS_SIGNATURE) return;
  const auto* nt =
      reinterpret_cast<const IMAGE_NT_HEADERS*>(base + dos->e_lfanew);
  if (nt->Signature != IMAGE_NT_SIGNATURE) return;
  const auto& import_dir =
      nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
  if (!import_dir.VirtualAddress) return;
  auto* descriptor = reinterpret_cast<const IMAGE_IMPORT_DESCRIPTOR*>(
      base + import_dir.VirtualAddress);
  for (; descriptor->Name; ++descriptor) {
    if (!descriptor->OriginalFirstThunk || !descriptor->FirstThunk) continue;
    const auto* names = reinterpret_cast<const IMAGE_THUNK_DATA*>(
        base + descriptor->OriginalFirstThunk);
    auto* iat = reinterpret_cast<IMAGE_THUNK_DATA*>(base + descriptor->FirstThunk);
    for (; names->u1.AddressOfData; ++names, ++iat) {
      if (names->u1.Ordinal & IMAGE_ORDINAL_FLAG64) continue;
      const auto* by_name = reinterpret_cast<const IMAGE_IMPORT_BY_NAME*>(
          base + names->u1.AddressOfData);
      if (std::strcmp(by_name->Name, "?IsGPUAccelerationAvailable@MF@@YA_NXZ") !=
          0)
        continue;
      DWORD old_protect{};
      if (VirtualProtect(&iat->u1.Function, sizeof(void*), PAGE_READWRITE,
                         &old_protect)) {
        iat->u1.Function =
            reinterpret_cast<ULONGLONG>(&pr_gpu_available_stub);
        VirtualProtect(&iat->u1.Function, sizeof(void*), old_protect,
                       &old_protect);
      }
      return;
    }
  }
}

}  // namespace

bool verify_frame_extent_suite_contract() {
  VideoFrameCpuWorlds frames;
  HostContext context;
  context.frames = &frames;
  auto record = std::make_unique<FrameRecord>();
  record->live = true;
  record->width = 256;
  record->height = 144;
  std::memcpy(record->world.data() + 36, &record->width, sizeof(record->width));
  std::memcpy(record->world.data() + 40, &record->height, sizeof(record->height));
  int ppix_token{};
  const auto ppix = reinterpret_cast<abi::PPixHand>(&ppix_token);
  std::memcpy(record->world.data() + 64, &ppix, sizeof(ppix));
  FrameRecord* tracked = record.get();
  context.gpu_frames.push_back(std::move(record));
  HostContext* previous = g_ctx;
  g_ctx = &context;
  size_t pixel_bytes{};
  abi::prRect bounds{};
  const bool valid = GPUDev_GetGPUPPixSize(ppix, &pixel_bytes) == 0 &&
      pixel_bytes == 256u * 144u * 16u &&
      PPix_GetBounds(ppix, &bounds) == 0 &&
      bounds.right == 256 && bounds.bottom == 144;
  // A formerly mis-bound InterfaceRef control pointer incremented this exact
  // member to 145; neither suite may report an extent larger than the world.
  tracked->height = 145;
  const bool rejects_mutation = GPUDev_GetGPUPPixSize(ppix, &pixel_bytes) != 0 &&
      PPix_GetBounds(ppix, &bounds) != 0;
  tracked->live = false;  // synthetic world has no VideoFrame to dispose
  g_ctx = previous;
  return valid && rejects_mutation;
}

// Drive one Premiere GPU-filter render. Returns true only when it produced a
// valid output frame into the guarded buffer; any failure returns false so the
// caller falls through to the ordinary PF SmartFX path (which, for a genuine
// GPU-only VR effect, surfaces its own 512 diagnostic - never worse than before
// this route existed).
bool run_pr_gpu_filter(const Request& request, VideoFrameCpuWorlds& frames,
                       smart_execution::Result& result) {
  // Every exit from this function names itself on stderr as a stage pair the
  // broker records without AEXCOMPAT_EXTENDED_DIAG (issue #1271 review). The
  // lifecycle containment above turned faults that used to take the worker
  // down - a loud record with a classification, an exit code and a minidump -
  // into a quiet fall-through to the PF path, and a plug-in that lands in
  // `rendered` with nothing saying the GPU route was tried and declined is the
  // silent success this project does not allow. Each `reason` is a fixed
  // lower-case identifier chosen here, which is the shape the broker's parser
  // admits - that check is what keeps plug-in authored text out of a report,
  // since the plug-in shares this stderr and can print `stage:` lines too.
  const char* outcome = "entered";
  // The `_begin` line names why the route was entered when the PF CPU path
  // was turned away first (issue #1283). Without it a `rendered` record whose
  // `_end` says `committed` cannot be told from one whose CPU path worked and
  // never needed the route, so a host callback refusal that the GPU route then
  // papered over would leave no trace in the sweep record a corpus comparison
  // reads - which needs no `AEXCOMPAT_EXTENDED_DIAG`, so this cannot be a
  // trace-only line. `render_sweep` lifts it to `worker.pr_gpu_route_entered_from`.
  // Same lower-case identifier shape as the `_end` reason, for the same parser.
  const char* const retry_cause = [] {
    switch (smart_setup::pr_gpu_retry_cause()) {
      case 512: return "cpu_internal_struct_damaged";
      case 516: return "cpu_bad_callback_param";
      default: return static_cast<const char*>(nullptr);
    }
  }();
  std::cerr << "stage:pr_gpu_route_begin";
  if (retry_cause) std::cerr << " reason=" << retry_cause;
  std::cerr << "\n" << std::flush;
  struct RouteOutcome {
    const char** reason;
    ~RouteOutcome() {
      std::cerr << "stage:pr_gpu_route_end reason=" << *reason << "\n"
                << std::flush;
    }
  } route_outcome{&outcome};
  const auto decline = [&outcome](const char* reason) {
    outcome = reason;
    return false;
  };
  const auto& plan = *request.plan;
  const int32_t width = plan.width;
  const int32_t height = plan.height;
  if (width <= 0 || height <= 0) return decline("bad_extent");
  const HMODULE module = active_plugin::effect_module;
  if (!module) return decline("no_module");
  const auto entry = reinterpret_cast<abi::PrGPUFilterEntryFn>(
      GetProcAddress(module, abi::kGPUFilterEntryExport));
  if (!entry) {
    return decline("no_entry_export");
  }
  if (!frames.pr_gpu_ready()) {
    return decline("gpu_unavailable");
  }
  ensure_suite_tables();

  // CreateGPUVideoFrame and the plug-in's own device work need the GPU backend
  // context current on this thread. The PF SmartFX GPU path establishes it via
  // begin_backend_context before its create_gpu; this route reaches create_gpu
  // outside that flow (VR effects do not GPU-negotiate), so establish it here.
  namespace transport = gpu_runtime::memory_world_transport;
  if (!transport::begin_backend_context(/*framework=*/3, /*device_index=*/0,
                                        frames.cuda_context())) {
    return decline("no_backend_context");
  }

  force_gpu_acceleration_available(module);

  HostContext context;
  context.frames = &frames;
  context.param_state = &params_rt::state();
  context.node_id = 1;
  context.width = width;
  context.height = height;
  context.cuda_context = frames.cuda_context();
  g_ctx = &context;
  struct ContextGuard {
    ~ContextGuard() {
      g_ctx = nullptr;
      gpu_runtime::memory_world_transport::end_backend_context(/*framework=*/3);
    }
  } context_guard;

  abi::piSuites suites{};
  suites.piInterfaceVer = 9;
  suites.utilFuncs = &g_util_funcs;

  abi::PrGPUFilter filter{};
  abi::PrGPUFilterInfo info{};
  int32_t startup_index = 0;
  PrRenderCrash crash;
  const abi::prSuiteError startup_error = guarded_entry(
      entry, abi::kPrSDKGPUFilterInterfaceVersion, &startup_index,
      /*inStartup=*/1, &suites, &filter, &info, &crash);
  if (pr_faulted(crash)) {
    report_pr_fault("startup", crash, module);
    return decline("startup_fault");
  }
  std::cerr << "stage:pr_gpu_startup_end error=" << startup_error << "\n"
            << std::flush;
  if (!abi::suite_ok(startup_error)) return decline("startup_error");
  bool shutdown_done = false;
  const auto shutdown = [&] {
    if (shutdown_done) return;
    shutdown_done = true;
    int32_t shutdown_index = 0;
    PrRenderCrash shutdown_crash;
    guarded_entry(entry, abi::kPrSDKGPUFilterInterfaceVersion, &shutdown_index,
                  /*inStartup=*/0, &suites, &filter, &info, &shutdown_crash);
    if (pr_faulted(shutdown_crash))
      report_pr_fault("shutdown", shutdown_crash, module);
  };
  // Startup is balanced by shutdown on every exit. Each one below calls it
  // explicitly - the success path has to shut the filter down before the
  // readback, so the call cannot simply be deferred to scope exit - and this
  // guard is the net for an exit that forgets to: with the lambda idempotent
  // it fires only when nothing else did. It is a maintenance net, not a
  // throw-safety property: no C++ handler exists above this frame, so MSVC
  // terminates at the throw point without unwinding, and an allocation failure
  // in the region below would take the worker rather than reach this
  // destructor. Declared after `context_guard`, so it runs first and the
  // filter shuts down while the GPU backend context is still current.
  struct ShutdownGuard {
    const decltype(shutdown)* run;
    ~ShutdownGuard() { (*run)(); }
  } shutdown_guard{&shutdown};
  // Startup succeeded, so it is balanced by shutdown from here on, including
  // when the filter table it filled in is unusable.
  if (!filter.CreateInstance || !filter.Render) {
    shutdown();
    return decline("no_filter_table");
  }

  // Build the input GPU PPix and upload the host's input pixels into it as
  // float32 ARGB. A float32 session's world uploads as-is; an 8/16bpc session
  // (issue #1271: every VR effect was 512 at depth 8/16 because this route was
  // float32-only and the PF CPU path is GPU-only) widens its world into a
  // float32 staging copy first, so the plug-in sees the 32f frame it renders.
  const int32_t session_pixel_bytes = plan.pixel_bytes;
  if (session_pixel_bytes != 4 && session_pixel_bytes != 8 &&
      session_pixel_bytes != 16) {
    shutdown();
    return decline("unsupported_depth");
  }
  void* input_pixels{};
  std::memcpy(&input_pixels, request.input_world->data() + 24,
              sizeof(input_pixels));
  const int32_t input_rowbytes =
      read_world<int32_t>(*request.input_world, abi_contract::LAYER_ROWBYTES_OFFSET);
  const int32_t float_rowbytes = width * 16;
  // Fail closed on a stride that cannot hold the row (mirrors
  // gpu_memcpy_frame's own check on the float32 side) rather than over-read.
  // Checked before any GPU frame exists so nothing is left to dispose.
  if (input_pixels &&
      (input_rowbytes < 0 ||
       static_cast<std::size_t>(input_rowbytes) <
           static_cast<std::size_t>(width) * session_pixel_bytes)) {
    shutdown();
    return decline("bad_input_stride");
  }
  std::vector<float> input_float32;
  const void* upload_pixels = input_pixels;
  int32_t upload_rowbytes = input_rowbytes;
  if (input_pixels && session_pixel_bytes != 16) {
    try {
      input_float32.resize(static_cast<std::size_t>(width) * height * 4);
    } catch (const std::exception&) {
      shutdown();
      return decline("input_staging_alloc");
    }
    for (int32_t y = 0; y < height; ++y) {
      const auto* row = static_cast<const unsigned char*>(input_pixels) +
                        static_cast<std::size_t>(y) * input_rowbytes;
      float* out_row = input_float32.data() + static_cast<std::size_t>(y) * width * 4;
      for (int32_t x = 0; x < width; ++x)
        render_pixel_transport::argb_to_argb32f(
            out_row + static_cast<std::size_t>(x) * 4,
            row + static_cast<std::size_t>(x) * session_pixel_bytes,
            session_pixel_bytes);
    }
    upload_pixels = input_float32.data();
    upload_rowbytes = float_rowbytes;
  }
  auto input_record = std::make_unique<FrameRecord>();
  input_record->width = width;
  input_record->height = height;
  if (!frames.pr_make_gpu_ppix(input_record->world, input_record->live, width,
                               height)) {
    shutdown();
    return decline("input_frame_alloc");
  }
  if (upload_pixels &&
      !frames.pr_upload(input_record->world, upload_pixels, upload_rowbytes,
                        width, height)) {
    shutdown();
    return decline("input_upload");
  }
  const abi::PPixHand input_ppix =
      reinterpret_cast<abi::PPixHand>(frames.pr_ppix(input_record->world));
  context.gpu_frames.push_back(std::move(input_record));

  abi::PrGPUFilterInstance instance{};
  instance.piSuitesP = &suites;
  instance.inDeviceIndex = 0;
  instance.inTimelineID = 1;
  instance.inNodeID = context.node_id;
  instance.ioPrivatePluginData = nullptr;
  // DisposeInstance is plug-in code as well; a fault there is contained and
  // recorded like the other three lifecycle calls, and never stops the shutdown
  // that follows it.
  const auto dispose_instance = [&] {
    if (!filter.DisposeInstance) return;
    PrRenderCrash dispose_crash;
    guarded_dispose_instance(&filter, &instance, &dispose_crash);
    if (pr_faulted(dispose_crash))
      report_pr_fault("dispose_instance", dispose_crash, module);
  };
  const abi::prSuiteError create_error =
      guarded_create_instance(&filter, &instance, &crash);
  if (pr_faulted(crash)) {
    report_pr_fault("create_instance", crash, module);
    shutdown();
    return decline("create_instance_fault");
  }
  if (!abi::suite_ok(create_error)) {
    // Deliberately not disposed: the plug-in reported that it did not create
    // the instance, so handing it back for disposal would be a call it never
    // agreed to take. Anything it allocated before deciding to fail is its own
    // to release at shutdown.
    shutdown();
    return decline("create_instance_error");
  }

  abi::PrGPUFilterRenderParams render_params{};
  render_params.inQuality = 4;  // Max
  render_params.inDownsampleFactorX = 1.0f;
  render_params.inDownsampleFactorY = 1.0f;
  render_params.inRenderWidth = static_cast<abi::csSDK_uint32>(width);
  render_params.inRenderHeight = static_cast<abi::csSDK_uint32>(height);
  render_params.inRenderPARNum = 1;
  render_params.inRenderPARDen = 1;
  render_params.inRenderField = 2;  // both fields

  // Hand the plug-in a valid outFrame destination (some effects check it before
  // rendering), but recover the rendered pixels from the CreateGPUPPix frame the
  // plug-in actually renders into - the VR filters ignore this destination and
  // return their own frame.
  auto output_record = std::make_unique<FrameRecord>();
  output_record->width = width;
  output_record->height = height;
  if (!frames.pr_make_gpu_ppix(output_record->world, output_record->live, width,
                               height)) {
    dispose_instance();
    shutdown();
    return decline("output_frame_alloc");
  }
  abi::PPixHand host_output_ppix =
      reinterpret_cast<abi::PPixHand>(frames.pr_ppix(output_record->world));
  context.gpu_frames.push_back(std::move(output_record));

  abi::PPixHand in_frames[1] = {input_ppix};
  abi::PPixHand out_frame = host_output_ppix;
  std::cerr << "stage:pr_gpu_render_begin\n" << std::flush;
  const abi::prSuiteError render_error = guarded_render(
      &filter, &instance, &render_params, in_frames, &out_frame, &crash);
  std::cerr << "stage:pr_gpu_render_end error=" << render_error << "\n"
            << std::flush;
  if (pr_faulted(crash)) {
    report_pr_fault("render", crash, module);
    dispose_instance();
    shutdown();
    return decline("render_fault");
  }

  // Locate the rendered frame, in order of how reliably it names the output:
  // (1) a plug-in frame named through outFrame, (2) the most recent plug-in
  // CreateGPUPPix frame (VR filters render there without writing outFrame),
  // (3) the host-provided output frame (plug-ins that render into *outFrame and
  // create nothing, e.g. VRColorGradient). Deferred disposal keeps every frame
  // live until after this readback.
  //
  // Limitation (issue #1058 follow-up): step 2 is a heuristic. A plug-in that
  // keeps several CreateGPUPPix frames alive (a ping-pong / multi-pass design),
  // or that renders its final result into the host outFrame while leaving an
  // undisposed scratch frame behind, can leave the real output in a frame this
  // loop does not choose - step 2 would pick the scratch frame before step 3
  // could reach the host frame. And step 3 trusts that a success-returning
  // plug-in fully wrote the host frame: one that reports success, allocates no
  // frame, and writes only a sub-rect (assuming the host pre-cleared or
  // pre-copied the input) would have its unwritten region read back as the
  // frame's recycled device memory, not zero. The dimension cross-check below
  // only rejects a *size* mismatch; a wrong or partially-written frame of the
  // right size is read as if it were the output. Every effect in the current
  // corpus produces a single fully-written output frame, so this holds for them;
  // widening the corpus needs a real output-frame signal.
  FrameRecord* out_record = nullptr;
  if (abi::suite_ok(render_error)) {
    // 1. The plug-in created its own frame and handed it back through outFrame.
    if (out_frame) {
      FrameRecord* named = find_frame(out_frame);
      if (named && named->plugin_created) out_record = named;
    }
    // 2. It created its own frame but did not repoint outFrame (the VR filters
    //    render into their CreateGPUPPix frame and leave outFrame alone).
    if (!out_record)
      for (auto it = context.gpu_frames.rbegin(); it != context.gpu_frames.rend();
           ++it)
        if ((*it)->plugin_created) {
          out_record = it->get();
          break;
        }
    // 3. It created no frame of its own and rendered into the host-provided
    //    output frame (the plain PF/Premiere contract: render into *outFrame).
    //    Only reachable when no plug-in frame exists, so this never shadows the
    //    #828 case (plug-in renders into its own frame, leaving the host frame
    //    zeroed) - that case always has a plugin_created frame above.
    if (!out_record && out_frame == host_output_ppix)
      out_record = find_frame(host_output_ppix);
  }

  dispose_instance();
  shutdown();

  // Read back the plug-in's own output extent, not the requested plan size. A
  // Premiere GPU filter may legitimately produce a frame of a different size
  // than requested - VRConverter, driven by its "Output Frame Ratio" popup,
  // reprojects a 256x256 equirect input to a 256x128 2:1 frame (Project
  // Direction 3: verify variable output size). Read the frame's size from its VF
  // world (offsets 36/40), not the requested plan or FrameRecord scalar
  // members. The world width/height are what
  // create_gpu validated the allocation against, so reading exactly that many
  // rows of that stride never over-reads the device allocation - the fail-closed
  // property the earlier plan-size cross-check provided. Reject only a
  // degenerate (non-positive) extent.
  int32_t out_frame_w = 0, out_frame_h = 0;
  if (out_record)
    frames.pr_world_dims(out_record->world, out_frame_w, out_frame_h);
  if (!abi::suite_ok(render_error)) return decline("render_error");
  if (!out_record || out_frame_w <= 0 || out_frame_h <= 0)
    return decline("no_output_frame");

  // The plug-in's frame is float32 ARGB. A float32 session downloads it
  // straight into the guarded output; an 8/16bpc session downloads into a
  // float32 staging copy and narrows it into the guarded output at the session
  // depth, so what leaves this route is a world of the depth the session
  // registered (the finalize copy, the hash and the pixel validation all read
  // it at `plan.pixel_bytes`). The output extent stays the plug-in's own.
  const int32_t out_float_rowbytes = out_frame_w * 16;
  const int32_t rowbytes = out_frame_w * session_pixel_bytes;
  if (!request.guarded->reset(static_cast<std::size_t>(rowbytes) * out_frame_h))
    return decline("output_buffer_alloc");
  *request.destination = request.guarded->data();
  if (!output_coverage::seed(*request.destination, request.guarded->size(),
          out_frame_w, out_frame_h, rowbytes, session_pixel_bytes))
    return decline("output_buffer_seed");
  std::vector<float> output_float32;
  void* download_pixels = request.guarded->data();
  if (session_pixel_bytes != 16) {
    // The extent is the plug-in's own; a staging copy the host cannot allocate
    // is a refused frame, the same shape as `guarded->reset` failing above.
    try {
      output_float32.resize(static_cast<std::size_t>(out_frame_w) * out_frame_h * 4);
    } catch (const std::exception&) {
      return decline("output_staging_alloc");
    }
    download_pixels = output_float32.data();
  }
  if (!frames.pr_download(out_record->world, download_pixels, out_float_rowbytes,
                          out_frame_w, out_frame_h))
    return decline("download_failed");
  // Native float32 output preserves non-finite words with a diagnostic.
  // Narrowing would turn NaN into 0 and +-inf into the bounds, so check the
  // original frame here and keep that lossy output rejected by finalize.
  // Held locally until the route commits: every field this function publishes
  // into `result` is written on the success path below, because a declined
  // route falls through to the ordinary PF render and must not colour its
  // verdict with what the GPU frame contained. That applies to `result` only -
  // the guarded buffer, `*request.destination` and the output world are
  // rewritten before the last failure returns and are not restored. The PF
  // path re-establishes all three before it renders, so the values a declined
  // route leaves behind describe this session's own depth and the plug-in's
  // extent rather than a foreign layout (before issue #1271 they described a
  // 16-byte float32 pixel in an 8-bit session).
  bool output_non_finite = false;
  if (session_pixel_bytes != 16) {
    output_non_finite =
        !std::all_of(output_float32.begin(), output_float32.end(),
                     [](float value) { return std::isfinite(value); });
    if (output_non_finite)
      std::cerr << "stage:pr_gpu_output_non_finite\n" << std::flush;
    for (int32_t y = 0; y < out_frame_h; ++y) {
      const float* row =
          output_float32.data() + static_cast<std::size_t>(y) * out_frame_w * 4;
      auto* out_row = request.guarded->data() + static_cast<std::size_t>(y) * rowbytes;
      for (int32_t x = 0; x < out_frame_w; ++x)
        render_pixel_transport::argb32f_to_argb(
            out_row + static_cast<std::size_t>(x) * session_pixel_bytes,
            row + static_cast<std::size_t>(x) * 4, session_pixel_bytes);
    }
  }

  // TEMP (#1058 correctness): dump the input and rendered output as raw float32
  // ARGB (the frames the plug-in saw and produced, before any session-depth
  // narrowing) so an AE-oracle comparison can settle the channel order.
  // Env-gated.
  if (const char* dump_path = std::getenv("AEXCOMPAT_PR_GPU_DUMP")) {
    const auto write_raw = [&](const std::string& path, const void* pixels,
                               int32_t w, int32_t h, int32_t src_rowbytes) {
      if (!pixels) return;
      std::ofstream file(path, std::ios::binary);
      const int32_t header[2] = {w, h};
      file.write(reinterpret_cast<const char*>(header), sizeof(header));
      for (int32_t y = 0; y < h; ++y)
        file.write(static_cast<const char*>(pixels) +
                       static_cast<std::size_t>(y) * src_rowbytes,
                   static_cast<std::size_t>(w) * 16);
    };
    write_raw(std::string(dump_path) + ".in", upload_pixels, width, height,
              upload_rowbytes);
    write_raw(std::string(dump_path) + ".out", download_pixels, out_frame_w,
              out_frame_h, out_float_rowbytes);
  }

  if (!render::prepare_world_layout(
          *request.output_world,
          {session_pixel_bytes, out_frame_w,
           out_frame_h, rowbytes},
          *request.destination) ||
      !request.formats->register_world(request.output_world->data(),
                                       request.dispatch_pixel_format))
    return decline("world_publish_failed");

  result.gpu_setup_error = 0;
  result.pre_error = 0;
  result.selector_error = 0;
  result.render_error = 0;
  result.output_non_finite = output_non_finite;
  result.rects_valid = true;
  result.empty_result_rect = false;
  result.result_rect = {0, 0, out_frame_w, out_frame_h};
  result.max_result_rect = {0, 0, out_frame_w, out_frame_h};
  result.result_within_request = true;
  result.output_width = out_frame_w;
  result.output_height = out_frame_h;
  result.output_rowbytes = rowbytes;
  outcome = output_non_finite ? "committed_non_finite" : "committed";
  return true;
}

}  // namespace aexcompat::worker_runtime::smart_dispatch::pr_host
