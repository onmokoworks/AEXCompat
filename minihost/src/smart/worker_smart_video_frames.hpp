#pragma once

#include "worker_world_safety.hpp"

#include <array>
#include <cstddef>
#include <cstdint>
#include <windows.h>

namespace aexcompat::worker_runtime::smart_dispatch {

enum class VideoFrameRuntimeAbi { unavailable, current, legacy };

// Adobe's own effects that depend on VideoFrame.dll expect a CPU SmartFX world
// to retain the private PPix backing created by that DLL.  The public
// PF_EffectWorld layout alone cannot manufacture that backing.  Keep this an
// optional dependency adapter: use only already-loaded Adobe modules, call
// their world lifecycle exports, and expose no guessed PPix layout here.
class VideoFrameCpuWorlds {
 public:
  // VideoFrame owns these LayerDefs (VF::NewPF_WorldWithNewVideoFrame /
  // CreateGPUVideoFrame fill and free them); they are not the host's
  // EffectWorldStorage and carry no PF_World facade prefix. The host worlds
  // this adapter copies to/from are EffectWorldStorage (HostWorld).
  using World = std::array<std::byte, 120>;
  using HostWorld = aexcompat::world_safety::EffectWorldStorage;

  static bool verify_create_gpu_frame_source_ref();
  static bool verify_memory_fill_boundary();
  static bool verify_runtime_abi_core();

  bool available();

  bool create_input(int32_t width, int32_t height, const HostWorld& source,
                    bool gpu, int32_t framework);
  bool create_output(int32_t width, int32_t height, bool gpu,
                     int32_t framework);

  World& input() { return input_; }
  World& output() { return output_; }

  bool initialize_gpu_host();

  bool uses_legacy_gpu_foundation() const {
    return abi_ == VideoFrameRuntimeAbi::legacy;
  }

  void* cuda_context() const { return gf_cuda_context_; }

  // --- Premiere GPU-filter host primitives (issue #1058) ---------------------
  // A standalone GPU PPix factory the Premiere GPU-filter host drives on demand
  // (the fixed input()/output() slots above are for the PF SmartFX GPU path).
  // The PPix handle lives at world+64: a VF-backed PPix that
  // VF::GetPPixHandFrameMapping maps, which is exactly what the plug-in reads.
  bool pr_gpu_ready();
  bool pr_make_gpu_ppix(World& world, bool& live, int32_t width,
                        int32_t height);
  bool pr_upload(World& world, const void* cpu, int32_t cpu_rowbytes,
                 int32_t width, int32_t height);
  bool pr_download(World& world, void* cpu, int32_t cpu_rowbytes,
                   int32_t width, int32_t height);
  void pr_dispose(World& world, bool& live);
  void* pr_ppix(const World& world) const;
  // The frame's dimensions as stored in its VF GPU world. create_gpu only
  // returns a live world whose width/height fields (offsets 36/40) equal the
  // requested size.
  void pr_world_dims(const World& world, int32_t& width, int32_t& height) const;
  // Raw CUDA device pointer backing a GPU frame, via the same VF frame mapping
  // the plug-in itself reads (borrowed, not released - mirrors gpu_memcpy_frame).
  void* pr_gpu_device_ptr(World& world);

  bool copy_output_to(HostWorld& destination);

  ~VideoFrameCpuWorlds();

 private:
  using CreateWorld = bool(__cdecl*)(uint32_t, uint32_t, uint64_t,
                                      const void*, void*);
  using DisposeWorld = void(__cdecl*)(void*);
  using ParConstructor = void*(__cdecl*)(void*, uint32_t, uint32_t);
  using GetWorldMapping = void*(__cdecl*)(void*, void*);
  using NewPPixFromMapping = void**(__cdecl*)(void*);
  using GetFrameFromPPix = void*(__cdecl*)(void*, void**);
  using InitWorldGpu = int32_t(__cdecl*)(void*, void*);
  using DisposeWorldGpu = void(__cdecl*)(void*);
  using InitializeVideoFrame = bool(__cdecl*)();
  using ShutdownVideoFrame = void(__cdecl*)();
  using InitializeAslFoundation = void(__cdecl*)();
  using TerminateAslFoundation = void(__cdecl*)();
  using InitializeGpuFoundation = void(__cdecl*)(
      bool, bool, bool, bool, bool, int32_t);
  using InitializeGpuFoundationLegacy = void(__cdecl*)(
      bool, bool, bool, bool, bool, int32_t, void*, void*, void*);
  using TerminateGpuFoundation = void(__cdecl*)();
  using IsGpuFoundationInitialized = bool(__cdecl*)();
  using GetPrimaryDevice = void*(__cdecl*)(void*, int32_t);
  using GetDeviceCount = uint32_t(__cdecl*)();
  using GetDevice = void*(__cdecl*)(void*, uint32_t);
  using CreateGpuFrame = int32_t(__cdecl*)(
      void*, const void*, uint64_t, uint32_t, uint32_t, const void*, int32_t,
      uint64_t, uint64_t, uint64_t, uint64_t, const void*, const void*);
  using EnsureGpuTransfer = int32_t(__cdecl*)(void*, const void*);
  using CreateGpuFrameFromHandle = int32_t(__cdecl*)(
      void*, const void*, const void*, uint64_t, uint32_t, uint32_t, uint64_t);
  using GetGpuPpix = void**(__cdecl*)(const void*);
  using GetGpuFrame = void*(__cdecl*)(void*, const void*);
  using ConvertToGpu = int32_t(__cdecl*)(
      void*, const void*, int32_t, const void*, const void*);
  using ConvertToCpu = int32_t(__cdecl*)(void*, void*);
  using NewPPixFromFrame = void**(__cdecl*)(void*);
  using PpixLock = int32_t(__cdecl*)(void**);
  using PpixUnlock = void(__cdecl*)(void**);
  using PpixPixels = char*(__cdecl*)(void**);
  using PpixRowbytes = int32_t(__cdecl*)(void**);
  using PpixCopy = int32_t(__cdecl*)(void**, void**, const int32_t*,
                                     const int32_t*, int32_t);
  using DisposePpix = void(__cdecl*)(void**);

  template <typename... Args>
  static int32_t create_gpu_frame_with_empty_source(CreateGpuFrame create,
                                                    Args... args);
  template <typename AnyWorld>
  static int32_t world_i32(const AnyWorld& world, std::size_t offset);
  template <typename AnyWorld>
  static void* world_pixels(const AnyWorld& world);
  static void release_interface_ref(std::array<std::byte, 24>& ref);
  static void* interface_pointer(const std::array<std::byte, 24>& ref);
  template <typename SourceWorld, typename DestinationWorld>
  static bool copy_pixels(const SourceWorld& source,
                          DestinationWorld& destination);
  bool copy_pixels_to_ppix(const World& source, World& destination) const;
  bool create_cpu(World& world, bool& live, int32_t width, int32_t height,
                  uint64_t pixel_format = 0x0008213A62675241ULL);
  bool initialize_gpu_foundation_at_module_root();
  bool create_gpu(World& world, bool& live, int32_t width, int32_t height,
                  int32_t framework);
  bool gpu_memcpy_frame(const World& gpu_world, void* cpu_buf,
                        int32_t cpu_rowbytes, int32_t width, int32_t height,
                        bool to_gpu);
  template <typename DestinationWorld>
  bool transfer_gpu_to_cpu(const World& gpu, DestinationWorld& destination);

  bool resolved_{};
  bool available_{};
  VideoFrameRuntimeAbi abi_{VideoFrameRuntimeAbi::unavailable};
  bool input_live_{};
  bool output_live_{};
  CreateWorld create_{};
  DisposeWorld dispose_{};
  ParConstructor par_ctor_{};
  FARPROC format_rowbytes_{};
  GetWorldMapping get_mapping_{};
  NewPPixFromMapping new_ppix_{};
  GetFrameFromPPix get_frame_{};
  InitWorldGpu init_gpu_{};
  DisposeWorldGpu dispose_gpu_{};
  InitializeVideoFrame initialize_video_frame_{};
  ShutdownVideoFrame shutdown_video_frame_{};
  InitializeAslFoundation initialize_asl_foundation_{};
  TerminateAslFoundation terminate_asl_foundation_{};
  InitializeGpuFoundation initialize_gpu_foundation_{};
  InitializeGpuFoundationLegacy initialize_gpu_foundation_legacy_{};
  TerminateGpuFoundation terminate_gpu_foundation_{};
  IsGpuFoundationInitialized is_gpu_foundation_initialized_{};
  GetPrimaryDevice get_primary_device_{};
  GetDeviceCount get_device_count_{};
  GetDevice get_device_{};
  CreateGpuFrame create_gpu_frame_{};
  EnsureGpuTransfer ensure_gpu_transfer_{};
  CreateGpuFrameFromHandle create_gpu_frame_from_handle_{};
  GetGpuPpix get_gpu_ppix_{};
  GetGpuFrame get_gpu_frame_{};
  ConvertToGpu convert_to_gpu_{};
  ConvertToCpu convert_to_cpu_{};
  NewPPixFromFrame new_ppix_from_frame_{};
  PpixLock ppix_lock_{};
  PpixUnlock ppix_unlock_{};
  PpixPixels ppix_pixels_{};
  PpixRowbytes ppix_rowbytes_{};
  PpixCopy ppix_copy_{};
  DisposePpix dispose_ppix_{};
  bool input_gpu_{};
  bool output_gpu_{};
  bool owns_gpu_foundation_{};
  bool owns_asl_foundation_{};
  bool owns_video_frame_{};
  void* gf_cuda_context_{};
  World input_{};
  World output_{};
};

}  // namespace aexcompat::worker_runtime::smart_dispatch
