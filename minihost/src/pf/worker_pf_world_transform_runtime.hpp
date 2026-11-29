#pragma once

#include "worker_world_safety.hpp"
#include "worker_world_registry.hpp"

#include <cstdint>

struct LegacyRect { int32_t left, top, right, bottom; };

namespace aexcompat::pf_world_transform {

struct Hooks {
  bool (__cdecl *resolve_world)(void*, int32_t, unsigned char*&, int32_t&,
                                int32_t&, int32_t&){};
  bool (__cdecl *resolve_dispatch_world_format)(
      const void*, world_safety::DispatchWorldFormat&){};
  const char* (__cdecl *pixel_format)(){};
  bool (__cdecl *set_pixel_format)(const char*){};
  bool (*bounded_argb8_world)(void*, unsigned char*&, int32_t&, int32_t&, int32_t&){};
  // Whether the world's pixel pointer is the base of a host-issued pixel
  // allocation (production wires `world_registry::hosts_world_pixels`:
  // PF_NEW_WORLD worlds plus AEGP platform/owned backings). Gate for the
  // foreign-operand fallback in the copy callbacks: a host-issued allocation
  // must stay under its own registry's fail-closed geometry check (issue
  // #700) and never be re-admitted by the declared-stride bounds check alone.
  // Dispatch-registered references are gated separately inside the fallback
  // (`world_safety::dispatch_world_reference_known`). Null disables the
  // fallback outright.
  bool (*world_pixels_owned)(void*){};
  world_safety::OwnedWorldResolution (*snapshot_owned_aegp_pf_world)(
      const void*, world_registry::AegpWorldSnapshot&){};
};

struct Telemetry {
  uint32_t* calls{};
  int32_t* last_x{};
  int32_t* last_y{};
  uint8_t* last_opacity{};
};

struct Context {
  Hooks hooks{};
  Telemetry telemetry{};
};

void configure(const Context& context);
bool configured() noexcept;

int32_t __cdecl fill_world8(void*, const void*, const LegacyRect*, void*);
int32_t __cdecl fill_world16(void*, const void*, const LegacyRect*, void*);
int32_t __cdecl fill_world_float(void*, const void*, const LegacyRect*, void*);
int32_t __cdecl premultiply_world8(void*, int32_t, void*);
int32_t __cdecl premultiply_color8(void*, void*, const void*, int32_t, void*);
int32_t __cdecl premultiply_color16(void*, void*, const void*, int32_t, void*);
int32_t __cdecl premultiply_color_float(void*, void*, const void*, int32_t, void*);
int32_t __cdecl convolve_world(void*, void*, const LegacyRect*, uint32_t, int32_t,
                               void*, void*, void*, void*, void*);
int32_t __cdecl blend_world(void*, const void*, const void*, int32_t, void*);
int32_t __cdecl copy_world8(void*, void*, void*, const LegacyRect*, const LegacyRect*);
int32_t __cdecl private_copy_world_area8(void*, void*, void*, const LegacyRect*,
                                         const LegacyRect*);
int32_t __cdecl copy_world_hq(void*, void*, void*, const LegacyRect*, const LegacyRect*);
int32_t __cdecl transform_world(void*, int32_t, uint32_t, int32_t, const void*,
                                const void*, const void*, const void*, int32_t, uint8_t,
                                const LegacyRect*, void*);
int32_t __cdecl transfer_rect(void*, int32_t, uint32_t, int32_t, const LegacyRect*,
                              const void*, const void*, const void*, int32_t, int32_t, void*);

int32_t __cdecl private_copy_world_nearest(void*, void*, void*, const LegacyRect*, const LegacyRect*);
int32_t __cdecl private_copy_world_premultiplied(void*, void*, void*, const LegacyRect*, const LegacyRect*);
int32_t __cdecl composite_rect8(void*, LegacyRect*, int32_t, void*, int32_t,
                                int32_t, int32_t, int32_t, void*);

const void* provide_world_transform1(void*);
const void* provide_fill_matte2(void*);

namespace detail {
bool resolve_dispatch_world_format(const void* world,
                                   world_safety::DispatchWorldFormat& result);
const char* pixel_format();
bool set_pixel_format(const char* value);
void set_fail_next_allocation_for_self_test(bool fail) noexcept;
}  // namespace detail

}  // namespace aexcompat::pf_world_transform
