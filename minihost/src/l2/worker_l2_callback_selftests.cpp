#include "worker_l2_callback_selftests.hpp"

#include "worker_l2_bootstrap.hpp"
#include "worker_classic_runtime.hpp"
#include "worker_fresh_case.hpp"
#include "worker_param_checkout_runtime.hpp"
#include "worker_parameter_runtime.hpp"
#include "worker_pf_suites_internal.hpp"
#include "worker_world_registry.hpp"
#include "worker_world_safety.hpp"

#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <iostream>
#include <mutex>
#include <vector>

namespace aexcompat::l2_detail {
using aexcompat::world_safety::DispatchWorldFormatScope;
using aexcompat::world_registry::kPixelFormatArgb32;
using aexcompat::world_registry::kPixelFormatArgb64;
constexpr int32_t kPfBadCallbackParam = 516;
}  // namespace aexcompat::l2_detail

// Asks `unwired_installed_offsets` (see its declaration for what the answer
// covers) of the production wiring, rather than of an AbiHooks a test filled in
// itself. The production builder remains in the worker entry; this TU calls
// that same builder so the probes exercise the pointers that ship.
//
// `make_bootstrap_abi_hooks` resets the callback diagnostics on entry, which is
// why this stays a self-test route - it runs before any plug-in is loaded and
// nothing else has recorded a call yet.
namespace aexcompat::l2_detail {
bool verify_production_utility_callback_table() {
  namespace boot = aexcompat::worker_runtime::effect_bootstrap;
  namespace contract = aexcompat::abi::x86_64_windows;
  boot::State state{};
  boot::install_callback_tables(state, ::make_bootstrap_abi_hooks());
  void* utils{};
  std::memcpy(&utils, state.input.data() + contract::IN_UTILS_OFFSET, sizeof(utils));
  if (utils != state.utils.data()) {
    std::cerr << "utility_callback_table: in_data->utils does not point at the "
                 "installed block\n" << std::flush;
    return false;
  }
  const auto unwired = boot::unwired_installed_offsets(state);
  // Name each hole, block and all. The verdict alone would leave an operator
  // bisecting the assignment list by hand, which is the work this route exists
  // to skip, and a bare offset would send them to the wrong list.
  for (const auto& slot : unwired)
    std::cerr << "utility_callback_table: unwired block=" << slot.block
              << " offset=" << slot.offset << "\n" << std::flush;
  return unwired.empty();
}

// Exercise the three formerly omitted utility slots through the installed
// in_data->utils pointer, not the PF Iterate suite's direct function pointers.
bool verify_production_iterate_utility_callbacks() {
  namespace boot = aexcompat::worker_runtime::effect_bootstrap;
  namespace contract = aexcompat::abi::x86_64_windows;
  using Lut = decltype(&iterate_lut8);
  using Origin = decltype(&iterate_origin16);
  const auto fail = [](const char* stage) {
    std::cerr << "utils_iterate_slots: " << stage << "\n" << std::flush;
    return false;
  };
  boot::State state{};
  boot::install_callback_tables(state, ::make_bootstrap_abi_hooks());
  void* utils{};
  std::memcpy(&utils, state.input.data() + contract::IN_UTILS_OFFSET, sizeof(utils));
  if (utils != state.utils.data()) return fail("in_data->utils pointer");
  auto read_slot = [&](std::size_t offset) {
    void* callback{};
    std::memcpy(&callback, static_cast<const std::byte*>(utils) + offset, sizeof(callback));
    return callback;
  };
  const auto lut = reinterpret_cast<Lut>(read_slot(contract::UTILS_ITERATE_LUT_OFFSET));
  const auto origin16 = reinterpret_cast<Origin>(read_slot(contract::UTILS_ITERATE_ORIGIN16_OFFSET));
  const auto non_clip16 = reinterpret_cast<Origin>(
      read_slot(contract::UTILS_ITERATE_ORIGIN_NON_CLIP_SRC16_OFFSET));
  if (!lut || !origin16 || !non_clip16) {
    std::cerr << "utils_iterate_slots: null callback"
              << " lut=" << (lut != nullptr)
              << " origin16=" << (origin16 != nullptr)
              << " non_clip16=" << (non_clip16 != nullptr) << "\n" << std::flush;
    return false;
  }
  DispatchWorldFormatScope worlds;
  auto make_world = [&](std::array<std::byte, aexcompat::world_safety::kEffectWorldSize>& world,
                        unsigned char* pixels, int32_t width, int32_t format) {
    world.fill(std::byte{});
    const int32_t rowbytes = width * (format == kPixelFormatArgb64 ? 8 : 4);
    const int32_t height = 1;
    const int32_t flags = format == kPixelFormatArgb64 ? 1 : 0;
    std::memcpy(world.data() + contract::LAYER_WORLD_FLAGS_OFFSET, &flags, sizeof(flags));
    std::memcpy(world.data() + contract::LAYER_DATA_OFFSET, &pixels, sizeof(pixels));
    std::memcpy(world.data() + contract::LAYER_ROWBYTES_OFFSET, &rowbytes, sizeof(rowbytes));
    std::memcpy(world.data() + contract::LAYER_WIDTH_OFFSET, &width, sizeof(width));
    std::memcpy(world.data() + contract::LAYER_HEIGHT_OFFSET, &height, sizeof(height));
    return worlds.register_world(world.data(), format);
  };
  std::array<unsigned char, 8> src8{10, 20, 30, 40, 50, 60, 70, 80}, dst8{};
  std::array<std::byte, aexcompat::world_safety::kEffectWorldSize> src8_world{}, dst8_world{};
  if (!make_world(src8_world, src8.data(), 2, kPixelFormatArgb32) ||
      !make_world(dst8_world, dst8.data(), 2, kPixelFormatArgb32)) return fail("argb8 registration");
  std::array<unsigned char, 256> invert{};
  for (std::size_t index = 0; index < invert.size(); ++index)
    invert[index] = static_cast<unsigned char>(255 - index);
  if (lut(nullptr, 0, 1, src8_world.data(), nullptr, nullptr, invert.data(), nullptr,
          nullptr, dst8_world.data()) != 0 ||
      dst8 != std::array<unsigned char, 8>{10, 235, 30, 40, 50, 195, 70, 80})
    return fail("lut pixel transform");
  dst8.fill(0x5a);
  if (lut(nullptr, 0, 1, src8_world.data(), nullptr, nullptr, invert.data(), nullptr,
          nullptr, nullptr) == 0 ||
      dst8 != std::array<unsigned char, 8>{0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a, 0x5a})
    return fail("lut bad argument");

  std::array<unsigned char, 8> src16{1, 2, 3, 4, 5, 6, 7, 8};
  std::array<unsigned char, 16> dst16{};
  std::array<std::byte, aexcompat::world_safety::kEffectWorldSize> src16_world{}, dst16_world{};
  if (!make_world(src16_world, src16.data(), 1, kPixelFormatArgb64) ||
      !make_world(dst16_world, dst16.data(), 2, kPixelFormatArgb64)) return fail("argb16 registration");
  struct Calls { int count{}; bool saw_zero{}; } calls{};
  const auto pixel = [](void* opaque, int32_t, int32_t, void* input, void* output) -> int32_t {
    auto& seen = *static_cast<Calls*>(opaque);
    const auto* bytes = static_cast<const unsigned char*>(input);
    seen.saw_zero = seen.saw_zero || std::all_of(bytes, bytes + 8,
                                                 [](unsigned char value) { return value == 0; });
    std::memcpy(output, input, 8);
    ++seen.count;
    return 0;
  };
  const std::array<int16_t, 2> origin{{0, 0}};
  const int32_t clipped_result = origin16(nullptr, 0, 1, src16_world.data(), nullptr,
                                          origin.data(), &calls, pixel, dst16_world.data());
  if (clipped_result != 0 || calls.count != 1 || calls.saw_zero ||
      !std::equal(src16.begin(), src16.end(), dst16.begin())) {
    std::cerr << "utils_iterate_slots: clipped_result=" << clipped_result
              << " calls=" << calls.count << " saw_zero=" << calls.saw_zero << "\n";
    return fail("origin16 clipped walk");
  }
  calls = {};
  dst16.fill(0xff);
  if (non_clip16(nullptr, 0, 1, src16_world.data(), nullptr, origin.data(), &calls,
                 pixel, dst16_world.data()) != 0 || calls.count != 2 || !calls.saw_zero ||
      !std::equal(src16.begin(), src16.end(), dst16.begin()) ||
      !std::all_of(dst16.begin() + 8, dst16.end(),
                   [](unsigned char value) { return value == 0; })) return fail("origin16 non-clipped walk");
  dst16.fill(0x5a);
  if (non_clip16(nullptr, 0, 1, src16_world.data(), nullptr, nullptr, &calls,
                 pixel, dst16_world.data()) == 0 ||
      !std::all_of(dst16.begin(), dst16.end(),
                   [](unsigned char value) { return value == 0x5a; })) return fail("origin16 bad argument");
  return true;
}

// PF_UtilCallbacks.composite_rect reached the way a plug-in reaches it: read
// the pointer back out of the installed `in_data->utils` block at the generated
// offset and call through it (issue #1252, Write_on's RENDER). The table check
// above proves the slot is non-null; this proves the pointer behind it is the
// composite that PF_Xfer_BEHIND / COPY / IN_FRONT describe and that malformed
// arguments come back as PF_Err_BAD_CALLBACK_PARAM with the destination
// untouched, rather than as a write through an unchecked world.
bool verify_production_composite_rect_callback() {
  namespace boot = aexcompat::worker_runtime::effect_bootstrap;
  namespace contract = aexcompat::abi::x86_64_windows;
  using CompositeRect = int32_t(__cdecl*)(void*, ::LegacyRect*, int32_t, void*, int32_t,
                                          int32_t, int32_t, int32_t, void*);
  boot::State state{};
  boot::install_callback_tables(state, ::make_bootstrap_abi_hooks());
  void* utils{};
  std::memcpy(&utils, state.input.data() + contract::IN_UTILS_OFFSET, sizeof(utils));
  CompositeRect composite{};
  std::memcpy(&composite, static_cast<const std::byte*>(utils) + contract::UTILS_COMPOSITE_RECT_OFFSET,
              sizeof(composite));
  if (!composite) {
    std::cerr << "utils_composite_rect: slot at offset " << contract::UTILS_COMPOSITE_RECT_OFFSET
              << " is null\n" << std::flush;
    return false;
  }
  void* effect_ref{};
  std::memcpy(&effect_ref, state.input.data() + contract::IN_EFFECT_REF_OFFSET, sizeof(effect_ref));

  // Two 2x1 ARGB8 worlds registered the way the classic render path registers
  // the input and output worlds. Layout offsets are the LAYER_* contract ones.
  DispatchWorldFormatScope worlds;
  auto make_world = [&](std::array<std::byte, aexcompat::world_safety::kEffectWorldSize>& world, unsigned char* pixels) {
    world.fill(std::byte{});
    const int32_t rowbytes = 8, width = 2, height = 1;
    std::memcpy(world.data() + contract::LAYER_DATA_OFFSET, &pixels, sizeof(pixels));
    std::memcpy(world.data() + contract::LAYER_ROWBYTES_OFFSET, &rowbytes, sizeof(rowbytes));
    std::memcpy(world.data() + contract::LAYER_WIDTH_OFFSET, &width, sizeof(width));
    std::memcpy(world.data() + contract::LAYER_HEIGHT_OFFSET, &height, sizeof(height));
    return worlds.register_world(world.data(), kPixelFormatArgb32);
  };
  // Source: two opaque pixels. Destination: pixel 0 transparent, pixel 1 opaque.
  std::array<unsigned char, 8> source{255, 200, 100, 50, 255, 10, 20, 30};
  std::array<unsigned char, 8> destination{0, 0, 0, 0, 255, 90, 80, 70};
  std::array<std::byte, aexcompat::world_safety::kEffectWorldSize> source_world{}, destination_world{};
  if (!make_world(source_world, source.data()) ||
      !make_world(destination_world, destination.data())) {
    std::cerr << "utils_composite_rect: world registration failed\n" << std::flush;
    return false;
  }
  ::LegacyRect whole{0, 0, 2, 1};
  bool passed = true;
  auto check = [&](bool condition, const char* what) {
    if (condition) return;
    passed = false;
    std::cerr << "utils_composite_rect: " << what << "\n" << std::flush;
  };
  // BEHIND (Write_on's mode): a transparent destination pixel takes the source,
  // an opaque one keeps its own value.
  check(composite(effect_ref, &whole, 255, &source_world, 0, 0, 0, 1, &destination_world) == 0,
        "PF_Xfer_BEHIND call failed");
  check((destination == std::array<unsigned char, 8>{255, 200, 100, 50, 255, 90, 80, 70}),
        "PF_Xfer_BEHIND result");
  // COPY at full opacity replaces the destination outright.
  destination = {0, 0, 0, 0, 255, 90, 80, 70};
  check(composite(effect_ref, &whole, 255, &source_world, 0, 0, 0, 0, &destination_world) == 0,
        "PF_Xfer_COPY call failed");
  check(destination == source, "PF_Xfer_COPY result");
  // IN_FRONT with an opaque source covers the destination.
  destination = {0, 0, 0, 0, 255, 90, 80, 70};
  check(composite(effect_ref, &whole, 255, &source_world, 0, 0, 0, 2, &destination_world) == 0,
        "PF_Xfer_IN_FRONT call failed");
  check(destination == source, "PF_Xfer_IN_FRONT result");
  // Fail-closed: each malformed call returns PF_Err_BAD_CALLBACK_PARAM (516) and
  // leaves the destination as it was.
  const std::array<unsigned char, 8> before = destination;
  check(composite(effect_ref, &whole, 255, &source_world, 0, 0, 0, 3, &destination_world) == kPfBadCallbackParam,
        "transfer mode 3 accepted");
  check(composite(effect_ref, &whole, 256, &source_world, 0, 0, 0, 1, &destination_world) == kPfBadCallbackParam,
        "opacity 256 accepted");
  check(composite(effect_ref, nullptr, 255, &source_world, 0, 0, 0, 1, &destination_world) == kPfBadCallbackParam,
        "null source rect accepted");
  check(composite(nullptr, &whole, 255, &source_world, 0, 0, 0, 1, &destination_world) == kPfBadCallbackParam,
        "null effect_ref accepted");
  check(composite(effect_ref, &whole, 255, nullptr, 0, 0, 0, 1, &destination_world) == kPfBadCallbackParam,
        "null source world accepted");
  check(composite(effect_ref, &whole, 255, &source_world, 0, 0, 3, 1, &destination_world) == kPfBadCallbackParam,
        "field 3 accepted");
  std::array<std::byte, aexcompat::world_safety::kEffectWorldSize> foreign_world{};
  unsigned char foreign_pixels[8]{};
  unsigned char* foreign_data = foreign_pixels;
  const int32_t foreign_rowbytes = 8, foreign_width = 2, foreign_height = 1;
  std::memcpy(foreign_world.data() + contract::LAYER_DATA_OFFSET, &foreign_data, sizeof(foreign_data));
  std::memcpy(foreign_world.data() + contract::LAYER_ROWBYTES_OFFSET, &foreign_rowbytes, sizeof(foreign_rowbytes));
  std::memcpy(foreign_world.data() + contract::LAYER_WIDTH_OFFSET, &foreign_width, sizeof(foreign_width));
  std::memcpy(foreign_world.data() + contract::LAYER_HEIGHT_OFFSET, &foreign_height, sizeof(foreign_height));
  check(composite(effect_ref, &whole, 255, &foreign_world, 0, 0, 0, 1, &destination_world) == kPfBadCallbackParam,
        "unregistered source world accepted");
  check(destination == before, "a rejected call wrote the destination");
  return passed;
}

// PF_UtilCallbacks.gaussian_kernel reached the way a plug-in reaches it: the
// pointer read back out of the installed `in_data->utils` block at the
// generated offset and called through it (issue #1253, Inner/Outer Key's
// RENDER). The table check proves the slot non-null; this proves the pointer
// behind it produces AE's PF_GaussianKernel values (radius 1, 1D, NORMALIZED
// -> 192, 380, 192, diameter 3; radius 1, 2D, unnormalized -> the ceil-radius
// bell rounded to 0..255 with the centre at 255) and that malformed calls come
// back as errors with the buffer untouched.
bool verify_production_gaussian_kernel_callback() {
  namespace boot = aexcompat::worker_runtime::effect_bootstrap;
  namespace contract = aexcompat::abi::x86_64_windows;
  using GaussianKernel = int32_t(__cdecl*)(void*, double, uint32_t, double, int32_t*, void*);
  boot::State state{};
  boot::install_callback_tables(state, ::make_bootstrap_abi_hooks());
  void* utils{};
  std::memcpy(&utils, state.input.data() + contract::IN_UTILS_OFFSET, sizeof(utils));
  GaussianKernel gaussian{};
  std::memcpy(&gaussian, static_cast<const std::byte*>(utils) + contract::UTILS_GAUSSIAN_KERNEL_OFFSET,
              sizeof(gaussian));
  if (!gaussian) {
    std::cerr << "utils_gaussian_kernel: slot at offset " << contract::UTILS_GAUSSIAN_KERNEL_OFFSET
              << " is null\n" << std::flush;
    return false;
  }
  void* effect_ref{};
  std::memcpy(&effect_ref, state.input.data() + contract::IN_EFFECT_REF_OFFSET, sizeof(effect_ref));
  bool passed = true;
  auto check = [&](bool condition, const char* what) {
    if (condition) return;
    passed = false;
    std::cerr << "utils_gaussian_kernel: " << what << "\n" << std::flush;
  };
  // Inner/Outer Key's call shape: 1D, NORMALIZED, longs; radius 1 -> 3 entries.
  std::array<int32_t, 9> kernel{};
  int32_t diameter = -1;
  check(gaussian(effect_ref, 1.0, 0x3, 1.0, &diameter, kernel.data()) == 0,
        "1D normalized call failed");
  check(diameter == 3, "1D normalized diameter");
  check((kernel[0] == 192 && kernel[1] == 380 && kernel[2] == 192),
        "1D normalized values (AE PF_GaussianKernel: 192, 380, 192)");
  // 2D unnormalized radius 1: the bell over hypot(x, y) / 2, times 255,
  // rounded: corners d = 0.7071 -> exp(-1.189) = 0.3045 -> 1 - 0.6955 * 1.102
  // = 0.2336 -> 60; edges d = 0.5 -> 129; centre 255.
  kernel.fill(-1);
  diameter = -1;
  check(gaussian(effect_ref, 1.0, 0x0, 1.0, &diameter, kernel.data()) == 0,
        "2D unnormalized call failed");
  check(diameter == 3, "2D diameter");
  check((kernel == std::array<int32_t, 9>{60, 129, 60, 129, 255, 129, 60, 129, 60}),
        "2D unnormalized values");
  // The multiplier scales before rounding and clamping (2.0 clamps the centre
  // at 255 and doubles the rest); a fractional radius ceils.
  kernel.fill(-1);
  check(gaussian(effect_ref, 0.5, 0x1, 2.0, &diameter, kernel.data()) == 0 && diameter == 3 &&
            kernel[1] == 255 && kernel[0] == kernel[2] && kernel[0] > 0 && kernel[0] < 255,
        "multiplier / fractional radius");
  // Fail-closed: AE's own refusals (negative radius, null outputs) and the
  // host's (null effect_ref, radius past the bound) leave the buffer untouched.
  kernel.fill(-1);
  diameter = -1;
  check(gaussian(effect_ref, -1.0, 0x1, 1.0, &diameter, kernel.data()) != 0, "negative radius accepted");
  check(gaussian(effect_ref, 1.0, 0x1, 1.0, nullptr, kernel.data()) != 0, "null diameter accepted");
  check(gaussian(effect_ref, 1.0, 0x1, 1.0, &diameter, nullptr) != 0, "null kernel accepted");
  check(gaussian(nullptr, 1.0, 0x1, 1.0, &diameter, kernel.data()) == kPfBadCallbackParam,
        "null effect_ref accepted");
  check(gaussian(effect_ref, 1e9, 0x1, 1.0, &diameter, kernel.data()) == kPfBadCallbackParam,
        "unbounded radius accepted");
  check(diameter == -1 && kernel == std::array<int32_t, 9>{-1, -1, -1, -1, -1, -1, -1, -1, -1},
        "a rejected call wrote its outputs");
  return passed;
}

// PF_InteractCallbacks.checkout_param / checkin_param reached through the
// installed in_data block, asked for slots past the published table (issue
// #1251, Pixel Motion Blur's checkout of Timewarp's slots 29/31 against a
// 5-slot table). AE 2026 answers those with PF_Err_NONE and an empty layer
// definition and takes the checkin (instruments/pf-checkout-index-probe,
// docs/CHECKOUT_PARAM_INDEX_OBSERVATION_2026-08-17.md); this proves the host
// does the same on both the classic-context and the hosted-table path, that
// the checkout is recorded (the checkin balances instead of counting as
// invalid), that an in-table slot still comes back with its definition, and
// that a negative slot and an unpublished table stay refused.
bool verify_redundant_param_checkin() {
  namespace wr = aexcompat::worker_runtime;
  namespace classic = wr::classic;
  auto& hosted = wr::parameters::state().checkout;
  bool passed = true;
  auto check = [&](bool condition, const char* message) {
    if (!condition) { passed = false; std::cerr << message << '\n'; }
  };
  int owner{}, foreign{};
  wr::parameters::Definition first{}, other{}, unknown{};
  auto reset = [&] {
    hosted.live.clear(); hosted.completed.clear(); hosted.definitions.clear();
    hosted.checkout_calls = hosted.checkin_calls = hosted.invalid_checkins = 0;
    hosted.redundant_checkins = hosted.automatic_checkins = 0;
    wr::parameters::state().records.assign(1, {});
    wr::parameters::state().records[0].type = 1;
    hosted.definitions[1] = {};
  };
  auto exercise = [&] {
    check(checkout_param(&owner, 1, 0, 1, 30, first.data()) == 0, "first checkout");
    check(checkin_param(&owner, first.data()) == 0, "first checkin");
    const auto saved = first;
    check(checkout_param(&owner, 1, 0, 1, 30, other.data()) == 0, "other checkout");
    check(checkin_param(&owner, first.data()) == 0, "redundant with another live");
    check(!param_checkouts_balanced(), "redundant must not consume another live checkout");
    check(checkin_param(&owner, other.data()) == 0, "other checkin");
    check(checkin_param(&owner, first.data()) == 0, "redundant with no live");
    check(first == saved, "redundant must not touch parameter bytes");
    check(param_checkouts_balanced(), "redundant must not fail balance");
    check(checkout_param(&owner, 1, 0, 1, 30, first.data()) == 0, "reuse address");
    check(checkout_param(&owner, 1, 0, 1, 30, first.data()) == 0, "nested checkout");
    check(checkin_param(&owner, first.data()) == 0, "nested first checkin");
    check(!param_checkouts_balanced(), "nested remaining checkout detected");
    check(checkin_param(&owner, first.data()) == 0, "nested last checkin");
    check(param_checkouts_balanced(), "nested checkout balances");
  };
  reset(); exercise();
  check(hosted.redundant_checkins == 2 && hosted.checkout_calls == 4 &&
        hosted.checkin_calls == 4 && hosted.invalid_checkins == 0, "hosted counters");
  classic::reset_selector_diagnostic();
  {
    classic::Context context;
    context.set_definition(1, {});
    exercise();
  }
  const auto diag = classic::diagnostics();
  check(diag.redundant_checkins == 2 && diag.checkout_calls == 4 &&
        diag.checkin_calls == 4 && diag.balanced, "classic counters");
  auto invalid = [&] {
    check(checkout_param(&owner, 1, 0, 1, 30, first.data()) == 0, "negative setup");
    check(checkin_param(&owner, unknown.data()) == 4, "unknown while live rejected");
    check(checkin_param(&foreign, first.data()) == 4, "foreign live rejected");
    check(checkin_param(&owner, nullptr) == 4, "null rejected");
    check(checkin_param(&owner, first.data()) == 0, "negative checks retain live checkout");
    check(checkin_param(&foreign, first.data()) == 4, "foreign completed rejected");
    check(!param_checkouts_balanced(), "invalid calls still fail balance");
  };
  reset(); invalid();
  check(hosted.invalid_checkins == 4 && hosted.checkin_calls == 1, "hosted invalid counts");
  {
    classic::Context context;
    context.set_definition(1, {});
    invalid();
    { classic::Context nested; check(checkin_param(&owner, first.data()) == 4,
                                    "nested context cannot inherit completed pointer"); }
  }
  reset();
  const wr::FreshCase::Defaults defaults = wr::parameters::state().records;
  wr::FreshCase first_case(defaults);
  const auto prior_classic = classic::diagnostics();
  check(prior_classic.invalid_checkins > 0 && !prior_classic.balanced &&
        prior_classic.redundant_checkins > 0, "classic failure and redundant reset setup");
  check(first_case.begin(), "fresh case begins");
  const auto fresh_classic = classic::diagnostics();
  check(fresh_classic.redundant_checkins == 0 &&
        fresh_classic.invalid_checkins == prior_classic.invalid_checkins &&
        fresh_classic.balanced == prior_classic.balanced &&
        fresh_classic.checkout_calls == prior_classic.checkout_calls &&
        fresh_classic.checkin_calls == prior_classic.checkin_calls &&
        fresh_classic.automatic_checkins == prior_classic.automatic_checkins,
        "fresh case resets only classic redundant telemetry, preserving lifecycle failures");
  hosted.definitions[1] = {};
  exercise();
  alignas(8) std::array<std::byte, aexcompat::world_safety::kEffectWorldSize> retained_world{};
  check(aexcompat::world_registry::new_world(nullptr, 2, 2, 1,
      aexcompat::world_registry::kPixelFormatArgb32, retained_world.data()) == 0,
      "global PF world allocated inside independent case");
  check(first_case.finish(), "redundant case is clean");
  wr::FreshCase next_case(defaults);
  check(next_case.begin(), "next case begins");
  aexcompat::world_registry::OwnedWorldSnapshot retained_snapshot{};
  check(aexcompat::world_registry::snapshot_owned_world(retained_world.data(), retained_snapshot),
      "global PF world survives case boundary");
  check(aexcompat::world_registry::dispose_world(nullptr, retained_world.data()) == 0,
      "later case can dispose retained global PF world");
  check(hosted.completed.empty() && hosted.redundant_checkins == 0,
        "next case forgets completed addresses and redundant counter");
  check(checkin_param(&owner, first.data()) == 4, "previous case address rejected");
  hosted.definitions[1] = {};
  check(checkout_param(&owner, 1, 0, 1, 30, first.data()) == 0, "leak setup");
  check(!next_case.finish(), "fresh-case leak detected");
  check(checkin_param(&owner, first.data()) == 0, "leak cleanup");
  reset();
  return passed;
}

bool verify_checkout_param_beyond_table() {
  namespace boot = aexcompat::worker_runtime::effect_bootstrap;
  namespace contract = aexcompat::abi::x86_64_windows;
  namespace classic = aexcompat::worker_runtime::classic;
  namespace parameters = aexcompat::worker_runtime::parameters;
  using Checkout = int32_t(__cdecl*)(void*, int32_t, int32_t, int32_t, uint32_t, void*);
  using Checkin = int32_t(__cdecl*)(void*, void*);
  boot::State state{};
  boot::install_callback_tables(state, ::make_bootstrap_abi_hooks());
  Checkout checkout{};
  Checkin checkin{};
  std::memcpy(&checkout, state.input.data() + contract::IN_INTER_OFFSET +
                             contract::INTER_CHECKOUT_PARAM_OFFSET, sizeof(checkout));
  std::memcpy(&checkin, state.input.data() + contract::IN_INTER_OFFSET +
                            contract::INTER_CHECKIN_PARAM_OFFSET, sizeof(checkin));
  if (!checkout || !checkin) {
    std::cerr << "checkout_param_beyond_table: inter slot is null\n" << std::flush;
    return false;
  }
  void* effect_ref{};
  std::memcpy(&effect_ref, state.input.data() + contract::IN_EFFECT_REF_OFFSET, sizeof(effect_ref));
  bool passed = true;
  auto check = [&](bool condition, const char* what) {
    if (condition) return;
    passed = false;
    std::cerr << "checkout_param_beyond_table: " << what << "\n" << std::flush;
  };
  const classic::ParameterDefinition zero{};
  auto marked = [](std::byte marker) {
    classic::ParameterDefinition definition{};
    definition.fill(marker);
    return definition;
  };
  constexpr int32_t kTime = 0, kStep = 1;
  constexpr uint32_t kScale = 30;
  // Classic-context path: the table the classic render publishes (slots 0..4,
  // Pixel Motion Blur's shape) with each slot carrying its own marker.
  {
    classic::Context context;
    for (int32_t slot = 0; slot <= 4; ++slot)
      context.set_definition(slot, marked(std::byte{static_cast<unsigned char>(0x10 + slot)}));
    for (const int32_t slot : {29, 31, 5}) {
      classic::ParameterDefinition definition = marked(std::byte{0xAB});
      check(checkout(effect_ref, slot, kTime, kStep, kScale, definition.data()) == 0,
            "classic: slot past the table refused");
      check(definition == zero, "classic: slot past the table did not come back empty");
      check(checkin(effect_ref, definition.data()) == 0,
            "classic: checkin of a past-the-table checkout refused");
    }
    classic::ParameterDefinition in_table{};
    check(checkout(effect_ref, 2, kTime, kStep, kScale, in_table.data()) == 0 &&
              in_table == marked(std::byte{0x12}),
          "classic: in-table slot lost its definition");
    check(checkin(effect_ref, in_table.data()) == 0, "classic: in-table checkin refused");
    classic::ParameterDefinition negative = marked(std::byte{0xAB});
    check(checkout(effect_ref, -1, kTime, kStep, kScale, negative.data()) != 0,
          "classic: negative slot accepted");
    check(negative == marked(std::byte{0xAB}), "classic: refused checkout wrote the def");
    check(context.checkouts_balanced(), "classic: checkouts did not balance");
  }
  {
    // No table published yet: nothing is "beyond" it, so the slot is refused.
    classic::Context unpublished;
    classic::ParameterDefinition definition = marked(std::byte{0xAB});
    check(checkout(effect_ref, 29, kTime, kStep, kScale, definition.data()) != 0,
          "classic: slot accepted before the table was published");
    check(definition == marked(std::byte{0xAB}), "classic: refused checkout wrote the def");
  }
  // Hosted-table path (no classic context; the lifecycle / smart routes).
  {
    auto& hosted = parameters::state().checkout;
    struct HostedScope {
      parameters::CheckoutState& hosted;
      ~HostedScope() {
        hosted.definitions.clear();
        std::lock_guard<std::mutex> lock(hosted.mutex);
        hosted.live.clear();
      }
    } hosted_scope{hosted};
    hosted.definitions.clear();
    {
      std::lock_guard<std::mutex> lock(hosted.mutex);
      hosted.live.clear();
    }
    classic::ParameterDefinition definition = marked(std::byte{0xAB});
    check(checkout(effect_ref, 29, kTime, kStep, kScale, definition.data()) != 0,
          "hosted: slot accepted with no table published");
    for (int32_t slot = 0; slot <= 4; ++slot)
      hosted.definitions[slot] = marked(std::byte{static_cast<unsigned char>(0x20 + slot)});
    for (const int32_t slot : {29, 31, 5}) {
      definition = marked(std::byte{0xAB});
      check(checkout(effect_ref, slot, kTime, kStep, kScale, definition.data()) == 0,
            "hosted: slot past the table refused");
      check(definition == zero, "hosted: slot past the table did not come back empty");
      check(checkin(effect_ref, definition.data()) == 0,
            "hosted: checkin of a past-the-table checkout refused");
    }
    definition = marked(std::byte{0xAB});
    check(checkout(effect_ref, -1, kTime, kStep, kScale, definition.data()) != 0,
          "hosted: negative slot accepted");
    std::lock_guard<std::mutex> lock(hosted.mutex);
    check(hosted.live.empty(), "hosted: checkouts did not balance");
  }
  return passed;
}

// AE's private get_callback_addr ids -5 and -2, obtained the way a plug-in
// obtains them: through the get_callback_addr slot read back out of the
// installed in_data->utils block (issue #985; Bulge asks for -5, Compound
// Blur / CC Cross Blur / Matte Choker for -2). Expected values are AE 2026's
// own answers, captured by hooking the live dispatcher with Frida
// (docs/PRIVATE_CALLBACK_IDS_OBSERVATION_2026-08-17.md): PFp_GaussianValue's
// curve for -5, and for -2 the 8-bit impulse responses and straight/premul
// alpha handling of the FLT.dll blur on synthetic worlds handed to AE's own
// function. Malformed calls fail closed with the world untouched.
bool verify_pf_private_callbacks() {
  namespace boot = aexcompat::worker_runtime::effect_bootstrap;
  namespace contract = aexcompat::abi::x86_64_windows;
  using GetCallbackAddr = int32_t(__cdecl*)(void*, int32_t, uint32_t, int32_t, void**);
  using Easing = double(__cdecl*)(double);
  using PrivateBlur = int32_t(__cdecl*)(void*, void*, double, void*, int32_t, void*);
  using PrivateCopy = int32_t(__cdecl*)(void*, void*, void*, const LegacyRect*,
                                        const LegacyRect*);
  boot::State state{};
  boot::install_callback_tables(state, ::make_bootstrap_abi_hooks());
  void* utils{};
  std::memcpy(&utils, state.input.data() + contract::IN_UTILS_OFFSET, sizeof(utils));
  GetCallbackAddr get_callback_addr{};
  std::memcpy(&get_callback_addr,
              static_cast<const std::byte*>(utils) + contract::UTILS_GET_CALLBACK_ADDR_OFFSET,
              sizeof(get_callback_addr));
  if (!get_callback_addr) {
    std::cerr << "pf_private_callbacks: get_callback_addr slot is null\n" << std::flush;
    return false;
  }
  void* effect_ref{};
  std::memcpy(&effect_ref, state.input.data() + contract::IN_EFFECT_REF_OFFSET, sizeof(effect_ref));
  bool passed = true;
  auto check = [&](bool condition, const char* what) {
    if (condition) return;
    passed = false;
    std::cerr << "pf_private_callbacks: " << what << "\n" << std::flush;
  };
  auto set_quality = [&](int32_t quality) {
    std::memcpy(state.input.data() + contract::IN_QUALITY_OFFSET, &quality, sizeof(quality));
  };

  // id -5: the same function for every (quality, mode); PFp_GaussianValue's
  // values as AE returned them (double, tolerance for the CRT's exp).
  void* raw_easing{};
  check(get_callback_addr(effect_ref, 1, 0, -5, &raw_easing) == 0 && raw_easing,
        "id -5 refused");
  for (int32_t quality = 0; quality <= 1; ++quality)
    for (uint32_t mode = 0; mode <= 2; ++mode) {
      void* other{};
      check(get_callback_addr(effect_ref, quality, mode, -5, &other) == 0 && other == raw_easing,
            "id -5 depends on quality/mode");
    }
  if (raw_easing) {
    const auto easing = reinterpret_cast<Easing>(raw_easing);
    auto close_to = [](double a, double b) { return std::fabs(a - b) <= 1e-12; };
    check(easing(0.0) == 1.0, "easing(0) != 1");
    check(close_to(easing(0.5), 0.5061259345505494), "easing(0.5)");
    check(close_to(easing(0.25), 0.847805274821874), "easing(0.25)");
    check(close_to(easing(0.9), 0.05856550493005852), "easing(0.9)");
    check(close_to(easing(1.0), 0.00019492200675952365), "easing(1.0)");
    check(easing(1.1) == 0.0 && easing(2.0) == 0.0, "easing(>1) != 0");
    check(close_to(easing(-0.5), 0.5061259345505494) && close_to(easing(-1.0), 0.00019492200675952365),
          "easing(negative)");
  }

  // id -2: mode 1 selects the straight-alpha entry, any other mode the
  // premultiplied one; quality does not matter at request time.
  void* raw_straight{};
  void* raw_premul{};
  void* raw_mode2{};
  void* raw_q0{};
  check(get_callback_addr(effect_ref, 1, 1, -2, &raw_straight) == 0 && raw_straight, "id -2 mode 1 refused");
  check(get_callback_addr(effect_ref, 1, 0, -2, &raw_premul) == 0 && raw_premul, "id -2 mode 0 refused");
  check(get_callback_addr(effect_ref, 1, 2, -2, &raw_mode2) == 0 && raw_mode2 == raw_premul, "id -2 mode 2");
  check(get_callback_addr(effect_ref, 0, 1, -2, &raw_q0) == 0 && raw_q0 == raw_straight, "id -2 quality 0");
  check(raw_straight != raw_premul, "id -2 mode 1 and mode 0 answer the same function");
  void* raw_unknown = reinterpret_cast<void*>(1);
  check(get_callback_addr(effect_ref, 1, 0, -3, &raw_unknown) == kPfBadCallbackParam && raw_unknown == nullptr,
        "id -3 answered");
  // Private COPY routes follow the CPU oracle, including q0 end-of-bin
  // replication and the q1 premultiplied four-byte sampler.
  {
    void* raw_copy{};
    void* raw_other_copy{};
    check(get_callback_addr(effect_ref, 1, 1, 9, &raw_copy) == 0 && raw_copy,
          "id 9 q1/m1 refused");
    check(get_callback_addr(effect_ref, 0, 1, 9, &raw_other_copy) == 0 && raw_other_copy,
          "id 9 q0/m1 refused");
    if (raw_copy && raw_other_copy) {
      DispatchWorldFormatScope copy_worlds;
      std::array<unsigned char, 16> copy_source_pixels{
          255, 10, 0, 0, 255, 20, 0, 0,
          255, 30, 0, 0, 255, 40, 0, 0};
      std::array<unsigned char, 4> copy_destination_pixels{};
      std::array<std::byte, aexcompat::world_safety::kEffectWorldSize> copy_source{};
      std::array<std::byte, aexcompat::world_safety::kEffectWorldSize> copy_destination{};
      auto make_copy_world = [&](auto& storage, unsigned char* data,
                                 int32_t rowbytes, int32_t width, int32_t height) {
        std::memcpy(storage.data() + contract::LAYER_DATA_OFFSET, &data, sizeof(data));
        std::memcpy(storage.data() + contract::LAYER_ROWBYTES_OFFSET, &rowbytes, sizeof(rowbytes));
        std::memcpy(storage.data() + contract::LAYER_WIDTH_OFFSET, &width, sizeof(width));
        std::memcpy(storage.data() + contract::LAYER_HEIGHT_OFFSET, &height, sizeof(height));
      };
      make_copy_world(copy_source, copy_source_pixels.data(), 8, 2, 2);
      make_copy_world(copy_destination, copy_destination_pixels.data(), 4, 1, 1);
      check(copy_worlds.register_world(copy_source.data(), kPixelFormatArgb32) &&
                copy_worlds.register_world(copy_destination.data(), kPixelFormatArgb32),
            "id 9 world registration");
      const auto area_copy = reinterpret_cast<PrivateCopy>(raw_copy);
      const auto other_copy = reinterpret_cast<PrivateCopy>(raw_other_copy);
      const int32_t copy_result = area_copy(effect_ref, copy_source.data(),
                                            copy_destination.data(), nullptr, nullptr);
      check(copy_result == 0 &&
                copy_destination_pixels == std::array<unsigned char, 4>{255, 25, 0, 0},
            "id 9 q1/m1 did not average 2x2 pixels");
      copy_destination_pixels.fill(0);
      check(other_copy(effect_ref, copy_source.data(), copy_destination.data(),
                       nullptr, nullptr) == 0 &&
                copy_destination_pixels == std::array<unsigned char, 4>{255, 40, 0, 0},
            "id 9 q0/m1 did not select the last source pixel");
      for (uint32_t mode : std::array<uint32_t, 2>{0, 2}) {
        void* raw_other_mode{};
        check(get_callback_addr(effect_ref, 1, mode, 9, &raw_other_mode) == 0 &&
                  raw_other_mode,
              "id 9 q1 other mode refused");
        if (!raw_other_mode) continue;
        copy_destination_pixels.fill(0);
        const auto copy_other_mode = reinterpret_cast<PrivateCopy>(raw_other_mode);
        check(copy_other_mode(effect_ref, copy_source.data(),
                              copy_destination.data(), nullptr, nullptr) == 0 &&
                  copy_destination_pixels ==
                      std::array<unsigned char, 4>{255, 25, 0, 0},
              "id 9 q1 other mode did not average opaque pixels");
      }
      copy_destination_pixels.fill(0);
      const LegacyRect one_pixel{0, 0, 1, 1};
      check(area_copy(effect_ref, copy_source.data(), copy_destination.data(),
                      &one_pixel, &one_pixel) == 0 &&
                copy_destination_pixels == std::array<unsigned char, 4>{255, 10, 0, 0},
            "id 9 q1/m1 changed explicit-rectangle behavior");
      std::array<unsigned char, 16> same_size_pixels{};
      std::array<std::byte, aexcompat::world_safety::kEffectWorldSize> same_size_world{};
      make_copy_world(same_size_world, same_size_pixels.data(), 8, 2, 2);
      check(copy_worlds.register_world(same_size_world.data(), kPixelFormatArgb32),
            "id 9 same-size world registration");
      check(area_copy(effect_ref, copy_source.data(), same_size_world.data(),
                      nullptr, nullptr) == 0 &&
                same_size_pixels == copy_source_pixels,
            "id 9 q1/m1 changed same-size behavior");

      // Noninteger height ratio: the first destination row covers source
      // rows [0, 1.5), the second [1.5, 3). Area weights are 1:0.5 and
      // 0.5:1 respectively, so 0/20/40 becomes 7/33 after rounding.
      std::array<unsigned char, 24> uneven_source_pixels{
          255, 0, 0, 0, 255, 0, 0, 0,
          255, 20, 0, 0, 255, 20, 0, 0,
          255, 40, 0, 0, 255, 40, 0, 0};
      std::array<unsigned char, 8> uneven_destination_pixels{};
      std::array<std::byte, aexcompat::world_safety::kEffectWorldSize> uneven_source{};
      std::array<std::byte, aexcompat::world_safety::kEffectWorldSize> uneven_destination{};
      make_copy_world(uneven_source, uneven_source_pixels.data(), 8, 2, 3);
      make_copy_world(uneven_destination, uneven_destination_pixels.data(), 4, 1, 2);
      check(copy_worlds.register_world(uneven_source.data(), kPixelFormatArgb32) &&
                copy_worlds.register_world(uneven_destination.data(), kPixelFormatArgb32),
            "id 9 uneven world registration");
      check(area_copy(effect_ref, uneven_source.data(), uneven_destination.data(),
                      nullptr, nullptr) == 0 &&
                uneven_destination_pixels ==
                    std::array<unsigned char, 8>{255, 7, 0, 0, 255, 33, 0, 0},
            "id 9 q1/m1 noninteger area weights");
      uneven_destination_pixels.fill(0xA5);
      check(area_copy(effect_ref, nullptr, uneven_destination.data(),
                      nullptr, nullptr) == kPfBadCallbackParam &&
                std::all_of(uneven_destination_pixels.begin(),
                            uneven_destination_pixels.end(),
                            [](unsigned char value) { return value == 0xA5; }),
            "id 9 malformed source modified destination");
    }
  }
  if (!raw_straight || !raw_premul) return false;
  const auto blur_straight = reinterpret_cast<PrivateBlur>(raw_straight);
  const auto blur_premul = reinterpret_cast<PrivateBlur>(raw_premul);

  // A 33x1 ARGB8 world registered like the classic render path's worlds.
  constexpr int32_t width = 33, height = 1, rowbytes = width * 4;
  DispatchWorldFormatScope worlds;
  std::array<unsigned char, static_cast<std::size_t>(rowbytes) * height> pixels{};
  std::array<std::byte, aexcompat::world_safety::kEffectWorldSize> world{};
  {
    unsigned char* data = pixels.data();
    std::memcpy(world.data() + contract::LAYER_DATA_OFFSET, &data, sizeof(data));
    std::memcpy(world.data() + contract::LAYER_ROWBYTES_OFFSET, &rowbytes, sizeof(rowbytes));
    std::memcpy(world.data() + contract::LAYER_WIDTH_OFFSET, &width, sizeof(width));
    std::memcpy(world.data() + contract::LAYER_HEIGHT_OFFSET, &height, sizeof(height));
    if (!worlds.register_world(world.data(), kPixelFormatArgb32)) {
      std::cerr << "pf_private_callbacks: world registration failed\n" << std::flush;
      return false;
    }
  }
  auto impulse = [&](unsigned char a, unsigned char r, unsigned char g, unsigned char b) {
    pixels.fill(0);
    pixels[16 * 4 + 0] = a; pixels[16 * 4 + 1] = r; pixels[16 * 4 + 2] = g; pixels[16 * 4 + 3] = b;
  };
  auto channel_row = [&](int channel, int first, int count) {
    std::vector<int> row;
    for (int i = 0; i < count; ++i) row.push_back(pixels[static_cast<std::size_t>(first + i) * 4 + channel]);
    return row;
  };
  const int32_t kHorizontalAll = 0x4f;  // horizontal, all channels, no repeat

  // Gaussian path (rho <= 1): AE's integer kernel, r=1 -> [64,127,64], r=2 -> [23,62,84,62,23].
  set_quality(1);
  impulse(255, 255, 255, 255);
  check(blur_premul(state.input.data(), nullptr, 1.0, nullptr, kHorizontalAll, world.data()) == 0, "premul r=1 refused");
  check(channel_row(0, 14, 5) == std::vector<int>{0, 64, 127, 64, 0}, "premul r=1 alpha kernel");
  check(channel_row(1, 14, 5) == std::vector<int>{0, 64, 127, 64, 0}, "premul r=1 red kernel");
  impulse(255, 255, 255, 255);
  check(blur_premul(state.input.data(), nullptr, 2.0, nullptr, kHorizontalAll, world.data()) == 0, "premul r=2 refused");
  check(channel_row(0, 13, 7) == std::vector<int>{0, 23, 62, 84, 62, 23, 0}, "premul r=2 kernel");
  // Box path (rho > 1): quality 1 = three passes, r=6.3 -> AE's 15-tap response;
  // quality 0 = one pass at 1.4x, r=6.3 -> [9,34x7,9].
  impulse(255, 255, 255, 255);
  check(blur_premul(state.input.data(), nullptr, 6.3, nullptr, kHorizontalAll, world.data()) == 0, "premul r=6.3 refused");
  check(channel_row(0, 9, 15) == std::vector<int>{2, 5, 9, 14, 21, 28, 32, 33, 32, 28, 21, 14, 9, 5, 2},
        "premul q1 r=6.3 kernel");
  set_quality(0);
  impulse(255, 255, 255, 255);
  check(blur_premul(state.input.data(), nullptr, 6.3, nullptr, kHorizontalAll, world.data()) == 0, "premul q0 r=6.3 refused");
  check(channel_row(0, 12, 9) == std::vector<int>{9, 34, 34, 34, 34, 34, 34, 34, 9}, "premul q0 r=6.3 kernel");
  // Straight vs premultiplied on a half-alpha impulse (a=127, r=204, g=102):
  // the straight entry keeps the color where alpha spreads, the premultiplied
  // one spreads the color values themselves.
  set_quality(1);
  impulse(127, 204, 102, 0);
  check(blur_straight(state.input.data(), nullptr, 1.0, nullptr, kHorizontalAll, world.data()) == 0, "straight r=1 refused");
  check(channel_row(0, 15, 3) == std::vector<int>{32, 63, 32} &&
        channel_row(1, 15, 3) == std::vector<int>{205, 205, 205} &&
        channel_row(2, 15, 3) == std::vector<int>{102, 102, 102},
        "straight half-alpha result");
  impulse(127, 204, 102, 0);
  check(blur_premul(state.input.data(), nullptr, 1.0, nullptr, kHorizontalAll, world.data()) == 0, "premul half-alpha refused");
  check(channel_row(0, 15, 3) == std::vector<int>{32, 63, 32} &&
        channel_row(1, 15, 3) == std::vector<int>{51, 101, 51} &&
        channel_row(2, 15, 3) == std::vector<int>{26, 51, 26},
        "premul half-alpha result");
  // Alpha-only channel flag leaves the colors alone (Matte Choker's 0x71).
  impulse(255, 200, 100, 50);
  check(blur_premul(state.input.data(), nullptr, 1.0, nullptr, 0x41, world.data()) == 0, "alpha-only refused");
  check(channel_row(0, 15, 3) == std::vector<int>{64, 127, 64} &&
        channel_row(1, 15, 3) == std::vector<int>{0, 200, 0}, "alpha-only result");
  // Radius 0 is a no-op that succeeds (AE builds no blur node), the pixels
  // untouched.
  impulse(255, 200, 100, 50);
  check(blur_premul(state.input.data(), nullptr, 0.0, nullptr, kHorizontalAll, world.data()) == 0 &&
        channel_row(1, 15, 3) == std::vector<int>{0, 200, 0}, "radius 0");
  // Both axes, straight, no repeat, on AE's 65x65 step world (opaque
  // (255,200,100,50) for x<32 && y<32, transparent elsewhere; r=1, flags
  // 0x6f): X pass premultiplied intermediate, Y pass unpremultiplies at the
  // end, zero beyond the world. Values are the ones AE's function wrote
  // (probe case "step m=1 q=1 r=1 flags=0x6f", 8-bit).
  {
    constexpr int32_t side = 65;
    std::vector<unsigned char> step(static_cast<std::size_t>(side) * side * 4);
    for (int32_t y = 0; y < side; ++y)
      for (int32_t x = 0; x < side; ++x) {
        auto* px = &step[(static_cast<std::size_t>(y) * side + x) * 4];
        const bool on = x < 32 && y < 32;
        px[0] = on ? 255 : 0; px[1] = on ? 200 : 0; px[2] = on ? 100 : 0; px[3] = on ? 50 : 0;
      }
    std::array<std::byte, aexcompat::world_safety::kEffectWorldSize> step_world{};
    unsigned char* data = step.data();
    const int32_t step_rowbytes = side * 4;
    std::memcpy(step_world.data() + contract::LAYER_DATA_OFFSET, &data, sizeof(data));
    std::memcpy(step_world.data() + contract::LAYER_ROWBYTES_OFFSET, &step_rowbytes, sizeof(step_rowbytes));
    std::memcpy(step_world.data() + contract::LAYER_WIDTH_OFFSET, &side, sizeof(side));
    std::memcpy(step_world.data() + contract::LAYER_HEIGHT_OFFSET, &side, sizeof(side));
    check(worlds.register_world(step_world.data(), kPixelFormatArgb32), "step world registration");
    check(blur_straight(state.input.data(), nullptr, 1.0, nullptr, 0x6f, step_world.data()) == 0,
          "straight two-axis step refused");
    auto at = [&](int32_t x, int32_t y, int32_t c) {
      return static_cast<int>(step[(static_cast<std::size_t>(y) * side + x) * 4 + c]);
    };
    // Corner (30..34, 30..34): alpha falls off in both axes, colors keep their
    // straight values, blue shows AE's premul/unpremul rounding (50/49/52).
    const std::vector<int> alpha_rows{255, 191, 64, 0, 0, 191, 143, 48, 0, 0, 64, 48, 16, 0, 0};
    std::vector<int> got_alpha, got_red, got_blue;
    for (int32_t y = 30; y < 33; ++y)
      for (int32_t x = 30; x < 35; ++x) {
        got_alpha.push_back(at(x, y, 0));
        got_red.push_back(at(x, y, 1));
        got_blue.push_back(at(x, y, 3));
      }
    check(got_alpha == alpha_rows, "two-axis straight alpha corner");
    check(got_red == std::vector<int>{200, 200, 199, 0, 0, 200, 200, 199, 0, 0, 200, 200, 199, 0, 0},
          "two-axis straight red corner");
    check(got_blue == std::vector<int>{50, 49, 52, 0, 0, 50, 49, 52, 0, 0, 50, 49, 52, 0, 0},
          "two-axis straight blue corner");
    check(at(33, 33, 0) == 0 && at(33, 33, 1) == 0, "two-axis straight outside the step");
    // World border: zero beyond the world in both axes (row 0 / column 0 of the
    // opaque region reads 143 at the corner, 191 along the edges).
    check(at(0, 0, 0) == 143 && at(1, 0, 0) == 191 && at(4, 0, 0) == 191 && at(0, 1, 0) == 191 &&
              at(0, 4, 0) == 191 && at(0, 0, 1) == 200 && at(4, 0, 1) == 200,
          "two-axis straight world border");
  }
  // 16-bit (ARGB64, 0..32768): the same integer gaussian weights and the same
  // three-pass box, values as AE wrote them into a 16-bit world (probe cases
  // "impulse deep m=0 q=1 r=1 / r=6.3", "halfalpha deep m=1 q=1 r=1").
  {
    constexpr int32_t deep_width = 33, deep_rowbytes = deep_width * 8;
    std::vector<uint16_t> deep(static_cast<std::size_t>(deep_width) * 4);
    std::array<std::byte, aexcompat::world_safety::kEffectWorldSize> deep_world{};
    uint16_t* data = deep.data();
    const int32_t one = 1;
    std::memcpy(deep_world.data() + contract::LAYER_DATA_OFFSET, &data, sizeof(data));
    std::memcpy(deep_world.data() + contract::LAYER_ROWBYTES_OFFSET, &deep_rowbytes, sizeof(deep_rowbytes));
    std::memcpy(deep_world.data() + contract::LAYER_WIDTH_OFFSET, &deep_width, sizeof(deep_width));
    std::memcpy(deep_world.data() + contract::LAYER_HEIGHT_OFFSET, &one, sizeof(one));
    check(worlds.register_world(deep_world.data(), kPixelFormatArgb64), "16-bit world registration");
    auto deep_impulse = [&](uint16_t a, uint16_t r, uint16_t g) {
      std::fill(deep.begin(), deep.end(), uint16_t{0});
      deep[16 * 4 + 0] = a; deep[16 * 4 + 1] = r; deep[16 * 4 + 2] = g;
    };
    auto deep_row = [&](int channel, int first, int count) {
      std::vector<int> row;
      for (int i = 0; i < count; ++i) row.push_back(deep[static_cast<std::size_t>(first + i) * 4 + channel]);
      return row;
    };
    set_quality(1);
    deep_impulse(32768, 32768, 32768);
    check(blur_premul(state.input.data(), nullptr, 1.0, nullptr, kHorizontalAll, deep_world.data()) == 0,
          "16-bit r=1 refused");
    check(deep_row(0, 15, 3) == std::vector<int>{8240, 16288, 8240} &&
              deep_row(1, 15, 3) == std::vector<int>{8240, 16288, 8240},
          "16-bit r=1 kernel");
    deep_impulse(32768, 32768, 32768);
    check(blur_premul(state.input.data(), nullptr, 6.3, nullptr, kHorizontalAll, deep_world.data()) == 0,
          "16-bit r=6.3 refused");
    // Exact: the 16-bit path rounds every pass to a whole step the way AE's
    // integer path does (kept in double, the 3rd pass lands one step off at
    // two taps).
    check(deep_row(0, 7, 19) == std::vector<int>{6, 57, 234, 593, 1134, 1856, 2721, 3549, 4094, 4276,
                                                 4094, 3549, 2721, 1856, 1134, 593, 234, 57, 6},
          "16-bit q1 r=6.3 kernel");
    deep_impulse(16384, 26214, 13107);
    check(blur_straight(state.input.data(), nullptr, 1.0, nullptr, kHorizontalAll, deep_world.data()) == 0,
          "16-bit straight refused");
    // Exact: green is 13106, not 13107, only when the 16-bit premultiply
    // truncates (13107 * 16384 / 32768 = 6553.5 -> 6553), which is what the
    // host does at that depth.
    check(deep_row(0, 15, 3) == std::vector<int>{4120, 8144, 4120} &&
              deep_row(1, 15, 3) == std::vector<int>{26214, 26214, 26214} &&
              deep_row(2, 15, 3) == std::vector<int>{13106, 13106, 13106},
          "16-bit straight half-alpha result");
  }
  // Fail-closed: each malformed call answers PF_Err_BAD_CALLBACK_PARAM (516)
  // and leaves the world untouched.
  impulse(255, 200, 100, 50);
  const auto before = pixels;
  check(blur_premul(nullptr, nullptr, 1.0, nullptr, kHorizontalAll, world.data()) == kPfBadCallbackParam,
        "null in_data accepted");
  check(blur_premul(state.input.data(), nullptr, 1.0, nullptr, kHorizontalAll, nullptr) == kPfBadCallbackParam,
        "null world accepted");
  check(blur_premul(state.input.data(), nullptr, -1.0, nullptr, kHorizontalAll, world.data()) == kPfBadCallbackParam,
        "negative radius accepted");
  check(blur_premul(state.input.data(), nullptr, 1.0, nullptr, kHorizontalAll | 0x200, world.data()) == kPfBadCallbackParam,
        "unknown flag accepted");
  check(blur_premul(state.input.data(), nullptr, 1.0, nullptr, 0x40, world.data()) == kPfBadCallbackParam,
        "no channel accepted");
  set_quality(2);
  check(blur_premul(state.input.data(), nullptr, 1.0, nullptr, kHorizontalAll, world.data()) == kPfBadCallbackParam,
        "quality 2 accepted");
  set_quality(1);
  std::array<std::byte, aexcompat::world_safety::kEffectWorldSize> foreign_world{};
  check(blur_premul(state.input.data(), nullptr, 1.0, nullptr, kHorizontalAll, foreign_world.data()) == kPfBadCallbackParam,
        "empty unregistered world accepted");
  auto other_in_data = state.input;
  void* wrong_ref = reinterpret_cast<void*>(0x1234);
  std::memcpy(other_in_data.data() + contract::IN_EFFECT_REF_OFFSET, &wrong_ref, sizeof(wrong_ref));
  check(blur_premul(other_in_data.data(), nullptr, 1.0, nullptr, kHorizontalAll, world.data()) == kPfBadCallbackParam,
        "foreign effect_ref accepted");
  check(pixels == before, "a rejected call wrote the world");
  return passed;
}

}  // namespace aexcompat::l2_detail
