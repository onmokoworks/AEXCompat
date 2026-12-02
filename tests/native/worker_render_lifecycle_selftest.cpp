// Behavioral self-test for what `begin_frame` hands FRAME_SETUP (issue #984).
//
// FRAME_SETUP is where an effect that declared PF_OutFlag_I_EXPAND_BUFFER
// revises the output extent. It is not only a place to write: AE's own Basic_3D
// derives its answer from what it finds in `out_data->width/height` on entry.
// The host used to leave those zero, so Basic_3D answered 1x1 - a shrink it had
// never declared PF_OutFlag_I_SHRINK_BUFFER for - the host refused the resize,
// and the frame died as an output-validation failure with RENDER never running.
//
// `begin_frame` takes its hooks as a table, so the contract is exercised with a
// recording fake: no plug-in, no worker process, no AEX.

#include "generated/aex_abi_contract.hpp"
#include "render_lifecycle.hpp"
#include "render_subsystem.h"
#include "resident_depth_oracle.hpp"

#include <windows.h>

#include <array>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <initializer_list>
#include <vector>

using namespace aexcompat::render_lifecycle;

namespace {

int failures = 0;

void check(bool condition, const char* what) {
  if (condition) return;
  std::fprintf(stderr, "FAIL: %s\n", what);
  ++failures;
}

// The offsets the classic runtime passes in its Layout. Written as literals so
// a contract regeneration that moved one has to be noticed here rather than
// absorbed, and then pinned against the generated contract so "noticed" is a
// build failure rather than a hope. The out_data ones matter most: the offer
// memcpys into them before FRAME_SETUP, so an offset that silently moved would
// have the host writing an extent over a neighbouring PF_OutData field.
constexpr std::size_t kOutWidth = 80;
constexpr std::size_t kOutHeight = 84;
constexpr std::size_t kWorldWidth = 36;
constexpr std::size_t kWorldHeight = 40;

constexpr std::size_t kOutOrigin = 88;
constexpr std::size_t kInOrigin = 276;

namespace contract = aexcompat::abi::x86_64_windows;
static_assert(kOutWidth == contract::OUT_WIDTH_OFFSET,
              "the extent this test offers is not where the host writes it");
static_assert(kOutHeight == contract::OUT_HEIGHT_OFFSET,
              "the extent this test offers is not where the host writes it");
static_assert(kOutOrigin == contract::OUT_ORIGIN_OFFSET,
              "the out_data origin this test states is not the one the host clears");
static_assert(kWorldWidth == contract::LAYER_WIDTH_OFFSET,
              "the world extent this test offers is not where the host reads it");
static_assert(kWorldHeight == contract::LAYER_HEIGHT_OFFSET,
              "the world extent this test offers is not where the host reads it");
static_assert(kInOrigin == contract::IN_OUTPUT_ORIGIN_X_OFFSET,
              "the in_data origin this test clears is not the one the host clears");
static_assert(kInOrigin + 4 == contract::IN_OUTPUT_ORIGIN_Y_OFFSET,
              "PF_InData::output_origin_y is no longer adjacent to output_origin_x");

// Filled by name for the same reason the runtime's own layout is: Layout is a
// long run of same-typed members, so positional init turns a field inserted
// into it into a silent one-slot shift rather than a build error.
constexpr Layout make_layout() {
  Layout layout{};
  layout.in_sequence_data = 320;
  layout.out_sequence_data = 56;
  layout.in_frame_data = 328;
  layout.out_frame_data = 72;
  layout.sequence_setup = 5;
  layout.sequence_setdown = 8;
  layout.frame_setup = 10;
  layout.frame_setdown = 12;
  layout.out_width = kOutWidth;
  layout.out_height = kOutHeight;
  layout.out_origin = kOutOrigin;
  layout.in_origin = kInOrigin;
  layout.world_width = kWorldWidth;
  layout.world_height = kWorldHeight;
  return layout;
}
constexpr Layout kLayout = make_layout();

// The full layout with one offset knocked out, for the cases that check an
// incomplete Layout offers nothing.
constexpr Layout layout_without(std::size_t Layout::*offset) {
  Layout layout = make_layout();
  layout.*offset = 0;
  return layout;
}

struct Buffers {
  unsigned char input[408]{};
  unsigned char output[408]{};
  unsigned char world[120]{};
};

struct Observation {
  int32_t width_on_entry{};
  int32_t height_on_entry{};
  int32_t out_origin_x_on_entry{};
  int32_t out_origin_y_on_entry{};
  int32_t in_origin_x_on_entry{};
  int32_t in_origin_y_on_entry{};
  int32_t selector{};
  int calls{};
  // What FRAME_SETUP writes back, so a fake can stand in for an expanding
  // effect as well as a passive one.
  bool revise{};
  int32_t revised_width{};
  int32_t revised_height{};
  bool state_origin{};
  int32_t origin_x{};
  int32_t origin_y{};
  int32_t answer{};
};

Observation g_observed;

int32_t recording_frame(void*, int32_t selector, void* input, void* output,
                        void**, void*) {
  if (selector != kLayout.frame_setup) return 0;
  ++g_observed.calls;
  g_observed.selector = selector;
  std::memcpy(&g_observed.width_on_entry,
              static_cast<unsigned char*>(output) + kOutWidth, sizeof(int32_t));
  std::memcpy(&g_observed.height_on_entry,
              static_cast<unsigned char*>(output) + kOutHeight, sizeof(int32_t));
  std::memcpy(&g_observed.out_origin_x_on_entry,
              static_cast<unsigned char*>(output) + kOutOrigin, sizeof(int32_t));
  std::memcpy(&g_observed.out_origin_y_on_entry,
              static_cast<unsigned char*>(output) + kOutOrigin + 4,
              sizeof(int32_t));
  std::memcpy(&g_observed.in_origin_x_on_entry,
              static_cast<unsigned char*>(input) + kInOrigin, sizeof(int32_t));
  std::memcpy(&g_observed.in_origin_y_on_entry,
              static_cast<unsigned char*>(input) + kInOrigin + 4,
              sizeof(int32_t));
  if (g_observed.revise) {
    std::memcpy(static_cast<unsigned char*>(output) + kOutWidth,
                &g_observed.revised_width, sizeof(int32_t));
    std::memcpy(static_cast<unsigned char*>(output) + kOutHeight,
                &g_observed.revised_height, sizeof(int32_t));
  }
  if (g_observed.state_origin) {
    std::memcpy(static_cast<unsigned char*>(output) + kOutOrigin,
                &g_observed.origin_x, sizeof(int32_t));
    std::memcpy(static_cast<unsigned char*>(output) + kOutOrigin + 4,
                &g_observed.origin_y, sizeof(int32_t));
  }
  return g_observed.answer;
}

void write_world_extent(Buffers& buffers, int32_t width, int32_t height) {
  std::memcpy(buffers.world + kWorldWidth, &width, sizeof(width));
  std::memcpy(buffers.world + kWorldHeight, &height, sizeof(height));
}

int32_t out_extent(const Buffers& buffers, std::size_t offset) {
  int32_t value{};
  std::memcpy(&value, buffers.output + offset, sizeof(value));
  return value;
}

Hooks recording_hooks() {
  Hooks hooks{};
  hooks.invoke_frame = &recording_frame;
  return hooks;
}

void frame_setup_receives_the_offered_output_extent() {
  Buffers buffers;
  write_world_extent(buffers, 256, 144);
  g_observed = {};

  const RenderLifecycle lifecycle = begin_frame(
      recording_hooks(), kLayout, buffers.input, buffers.output, nullptr,
      buffers.world);

  check(g_observed.calls == 1, "FRAME_SETUP is dispatched once");
  check(g_observed.width_on_entry == 256 && g_observed.height_on_entry == 144,
        "FRAME_SETUP sees the output world's extent in out_data, not zero");
  check(lifecycle.frame_started && lifecycle.setup_error == 0,
        "a successful FRAME_SETUP starts the frame");
  // The host reads back what the effect left, so a passive effect must leave
  // the offered extent rather than a zero the caller would have to interpret.
  check(out_extent(buffers, kOutWidth) == 256 && out_extent(buffers, kOutHeight) == 144,
        "a FRAME_SETUP that writes nothing leaves the offered extent standing");
}

void an_expanding_effect_still_overrides_what_it_was_offered() {
  Buffers buffers;
  write_world_extent(buffers, 256, 144);
  g_observed = {};
  g_observed.revise = true;
  g_observed.revised_width = 300;
  g_observed.revised_height = 200;

  begin_frame(recording_hooks(), kLayout, buffers.input, buffers.output, nullptr,
              buffers.world);

  check(g_observed.width_on_entry == 256 && g_observed.height_on_entry == 144,
        "an expanding effect is offered the extent before it revises it");
  check(out_extent(buffers, kOutWidth) == 300 && out_extent(buffers, kOutHeight) == 200,
        "the effect's revision survives the offer");
}

void a_layout_without_extent_offsets_leaves_out_data_untouched() {
  // The classic runtime is the only caller today, but the offsets are Layout
  // fields rather than constants precisely so a second caller can decline. One
  // that names none of them must not have the offer made on its behalf: offset
  // zero is a field in both structs, not "absent".
  Buffers buffers;
  write_world_extent(buffers, 256, 144);
  constexpr Layout bare =
      aexcompat::render_lifecycle::without_extent_negotiation(kLayout);
  g_observed = {};

  begin_frame(recording_hooks(), bare, buffers.input, buffers.output, nullptr,
              buffers.world);

  check(g_observed.width_on_entry == 0 && g_observed.height_on_entry == 0,
        "a Layout with no extent offsets offers nothing");

  // Every single extent offset the offer depends on, knocked out one at a
  // time: each one missing is the same refusal, from either side of the
  // transfer.
  for (const Layout& partial :
       {layout_without(&Layout::out_width), layout_without(&Layout::out_height),
        layout_without(&Layout::world_width),
        layout_without(&Layout::world_height)}) {
    Buffers half;
    write_world_extent(half, 256, 144);
    g_observed = {};
    begin_frame(recording_hooks(), partial, half.input, half.output, nullptr,
                half.world);
    check(g_observed.width_on_entry == 0 && g_observed.height_on_entry == 0,
          "a Layout naming only one side of the offer offers nothing");
    check(out_extent(half, 0) == 0,
          "an incomplete Layout does not write an extent to offset zero");
  }

  // Origin is a separate, paired contract. Missing either origin offset must
  // not suppress the extent offer, nor clear only one side of the answer.
  for (const Layout& partial : {layout_without(&Layout::out_origin),
                                layout_without(&Layout::in_origin)}) {
    Buffers half;
    write_world_extent(half, 256, 144);
    const int32_t stale_origin[2]{22, 28};
    std::memcpy(half.output + kOutOrigin, stale_origin, sizeof(stale_origin));
    std::memcpy(half.input + kInOrigin, stale_origin, sizeof(stale_origin));
    g_observed = {};
    begin_frame(recording_hooks(), partial, half.input, half.output, nullptr,
                half.world);
    check(g_observed.width_on_entry == 256 &&
              g_observed.height_on_entry == 144,
          "origin offsets do not participate in the extent offer");
    check(out_extent(half, kOutOrigin) == 22,
          "a partial origin layout leaves out_data untouched");
    int32_t in_x{};
    std::memcpy(&in_x, half.input + kInOrigin, sizeof(in_x));
    check(in_x == 22, "and leaves in_data untouched too");
  }
}

void an_earlier_frames_answer_does_not_carry_into_the_next() {
  // `out_data` is one buffer for the whole session and nothing else clears it,
  // so a value found in these fields is an earlier frame's answer. Carrying it
  // forward would hand FRAME_SETUP an extent the host is no longer offering and
  // leave RENDER reading an origin nobody asked for this frame (#843's reuse,
  // seen from the output side).
  Buffers buffers;
  write_world_extent(buffers, 256, 144);
  const int32_t stale_extent[2]{300, 200};
  const int32_t stale_origin[2]{-44, -44};
  std::memcpy(buffers.output + kOutWidth, &stale_extent[0], sizeof(int32_t));
  std::memcpy(buffers.output + kOutHeight, &stale_extent[1], sizeof(int32_t));
  std::memcpy(buffers.output + kOutOrigin, stale_origin, sizeof(stale_origin));
  std::memcpy(buffers.input + kInOrigin, stale_origin, sizeof(stale_origin));
  g_observed = {};

  begin_frame(recording_hooks(), kLayout, buffers.input, buffers.output, nullptr,
              buffers.world);

  check(g_observed.width_on_entry == 256 && g_observed.height_on_entry == 144,
        "a previous frame's extent is replaced by the one being offered");
  check(out_extent(buffers, kOutOrigin) == 0 && out_extent(buffers, kOutOrigin + 4) == 0,
        "a previous frame's origin is cleared before FRAME_SETUP");
  int32_t in_x{}, in_y{};
  std::memcpy(&in_x, buffers.input + kInOrigin, sizeof(in_x));
  std::memcpy(&in_y, buffers.input + kInOrigin + 4, sizeof(in_y));
  check(in_x == 0 && in_y == 0,
        "in_data's copy of the origin is cleared too, so an effect that reads "
        "it during FRAME_SETUP sees this frame's state");
}

void an_origin_stated_this_frame_survives() {
  // Clearing the origin must not stop the effect from stating one: the clear
  // happens before FRAME_SETUP, and what the effect writes is what the caller
  // transfers into in_data.
  Buffers buffers;
  write_world_extent(buffers, 256, 144);
  g_observed = {};
  g_observed.revise = true;
  g_observed.revised_width = 300;
  g_observed.revised_height = 200;
  g_observed.state_origin = true;
  // PF_OutData::origin's own convention: where the input's (0,0) lands inside
  // the grown output, so non-negative. A negative pair would be a shape the
  // host refuses (see the origin bounds case below), which would make this a
  // fixture describing an answer that never survives prepare_output.
  g_observed.origin_x = 22;
  g_observed.origin_y = 28;

  begin_frame(recording_hooks(), kLayout, buffers.input, buffers.output, nullptr,
              buffers.world);

  check(out_extent(buffers, kOutOrigin) == 22 &&
            out_extent(buffers, kOutOrigin + 4) == 28,
        "an origin stated during FRAME_SETUP survives the clear");
}

void a_null_world_offers_nothing() {
  Buffers buffers;
  g_observed = {};

  begin_frame(recording_hooks(), kLayout, buffers.input, buffers.output, nullptr,
              nullptr);

  check(g_observed.calls == 1, "FRAME_SETUP still runs without an output world");
  check(g_observed.width_on_entry == 0 && g_observed.height_on_entry == 0,
        "a null world is not dereferenced for an extent");
}

void a_refused_frame_setup_does_not_start_the_frame() {
  Buffers buffers;
  write_world_extent(buffers, 256, 144);
  g_observed = {};
  g_observed.answer = 512;

  const RenderLifecycle lifecycle = begin_frame(
      recording_hooks(), kLayout, buffers.input, buffers.output, nullptr,
      buffers.world);

  check(!lifecycle.frame_started, "a refused FRAME_SETUP does not start the frame");
  check(lifecycle.setup_error == 512, "the refusal reaches the caller unchanged");
}

// `prepare_output`'s two ways of declining, which live in render_subsystem so
// they can be tested away from the dispatch owner they are called from. The
// zero pair is how an effect declined before the offer existed; the equal pair
// is how it declines now that it is handed the extent it already has.
void a_declined_resize_is_recognised_from_either_shape() {
  using aexcompat::render::output_extent_unchanged;
  check(output_extent_unchanged(256, 144, 0, 0), "a zero extent is no resize");
  check(output_extent_unchanged(256, 144, 256, 144),
        "restating the offered extent is no resize");
  check(!output_extent_unchanged(256, 144, 300, 200), "an expand is a resize");
  check(!output_extent_unchanged(256, 144, 128, 72), "a shrink is a resize");
  // One axis moving is still a resize; the host has to re-lay the world for it.
  check(!output_extent_unchanged(256, 144, 256, 200), "one axis moving is a resize");
  check(!output_extent_unchanged(256, 144, 300, 144), "the other axis too");
  // Deliberately exact. A half-zero or negative pair is a malformed answer, not
  // a decline: absorbing it here would swallow the output-validation diagnostic
  // `validate_output_extent` owes for it.
  check(!output_extent_unchanged(256, 144, 256, 0), "a half-zero extent is not a decline");
  check(!output_extent_unchanged(256, 144, 0, 144), "either half");
  check(!output_extent_unchanged(256, 144, -256, -144), "a negative extent is not a decline");
  check(!aexcompat::render::validate_output_extent(256, 144, 256, 0, 0xFFFFFFFFu),
        "and validation refuses the half-zero pair whatever the flags say");
  // `validate_output_extent` decides declining by calling the predicate above,
  // so a decline passes validation without any flag being advertised. That is
  // what lets `prepare_output` check one and then the other without the two
  // disagreeing about what a 0x0 answer means.
  check(aexcompat::render::validate_output_extent(256, 144, 0, 0, 0u),
        "a zero pair passes validation with no resize flag advertised");
  check(aexcompat::render::validate_output_extent(256, 144, 256, 144, 0u),
        "and so does restating the offered extent");
}

// PF_OutData::origin is where the input buffer's top-left sits in the output
// buffer (AE_Effect.h, on the in_data field it is copied into). Positive for an
// expand, negative for a crop. The host does not index with it, so the check is
// only that it is not absurd and that the input it places still reaches the
// output at all.
void a_stated_origin_has_to_reach_the_output() {
  using aexcompat::render::validate_output_origin;
  check(validate_output_origin(0, 0, 256, 144, 256, 144),
        "no offset at the same extent reaches the output");
  check(validate_output_origin(22, 28, 256, 144, 300, 200),
        "an expand's inset reaches the output");
  check(validate_output_origin(44, 56, 256, 144, 300, 200),
        "an inset that exactly fills the output reaches it");
  // A crop states where the input's corner is relative to the window it kept,
  // which is above and left of it, so the origin is negative. Refusing that was
  // wrong twice over: it is the canonical PF_OutFlag_I_SHRINK_BUFFER answer, and
  // an extent `validate_output_extent` accepts must not then be rejected here.
  check(validate_output_origin(-3, -2, 16, 12, 8, 6),
        "a crop to an inner rect states a negative origin and is accepted");
  check(validate_output_origin(0, 0, 16, 12, 12, 8),
        "a shrink at the output's own origin reaches it");
  check(validate_output_origin(0, 0, 256, 144, 1, 1),
        "and the smallest shrink of all still reaches it");
  // Placing the input entirely off the output describes nothing in the buffer.
  check(!validate_output_origin(300, 0, 256, 144, 300, 200),
        "an origin at the far edge puts the input past the output");
  check(!validate_output_origin(0, 200, 256, 144, 300, 200),
        "the other axis too");
  check(!validate_output_origin(-256, 0, 256, 144, 300, 200),
        "an origin a whole source-width above the output puts it past the other side");
  check(!validate_output_origin(0, -144, 256, 144, 300, 200), "and that axis too");
  check(!validate_output_origin(1 << 25, 0, 256, 144, 300, 200),
        "an absurd magnitude is refused before anything derives arithmetic from it");
  check(!validate_output_origin(0, -(1 << 25), 256, 144, 300, 200),
        "in either direction");
  check(!validate_output_origin(0, 0, 16, 12, -1, 8),
        "a negative output extent is refused rather than read as unbounded");
  check(!validate_output_origin(0, 0, -1, 12, 12, 8), "as is a negative source extent");
}

// AE 25.1 Software oracle: 67x49, full input extent, Classic 8/16 bpc.
// The same nine tuples were observed with opaque and transparent-border input.
void the_extent_hint_uses_input_coordinates() {
  using aexcompat::render::classic_extent_geometry;
  struct Point { int width, height, x, y; std::array<int32_t, 4> hint, extent; };
  const Point points[] = {
      {67,49,0,0, {0,0,67,49}, {0,0,67,49}},
      {67,49,5,3, {0,0,62,46}, {-5,-3,62,46}},
      {67,49,-5,-3, {5,3,67,49}, {5,3,72,52}},
      {83,61,0,0, {0,0,67,49}, {0,0,83,61}},
      {83,61,5,3, {0,0,67,49}, {-5,-3,78,58}},
      {83,61,-5,-3, {5,3,67,49}, {5,3,88,64}},
      {51,37,0,0, {0,0,51,37}, {0,0,51,37}},
      {51,37,5,3, {0,0,46,34}, {-5,-3,46,34}},
      {51,37,-5,-3, {5,3,56,40}, {5,3,56,40}},
  };
  for (const auto& point : points) {
    const auto result = classic_extent_geometry({0,0,67,49}, point.width,
        point.height, point.x, point.y);
    check(result.input_hint == point.hint, "Classic hint matches AE oracle");
    check(result.output_extent == point.extent, "output extent matches AE oracle");
    // Transform the source-coordinate hint before using it as an output
    // address. In particular the negative-origin shrink's right edge is 56,
    // not 51; clipping the untransformed hint would lose valid input pixels.
    check(result.input_hint[0] + point.x >= 0 && result.input_hint[1] + point.y >= 0 &&
          result.input_hint[2] + point.x <= point.width &&
          result.input_hint[3] + point.y <= point.height,
          "translated hint stays inside allocated output");
  }
  // General intersection cases, host tests rather than additional AE points.
  check(classic_extent_geometry({7,5,60,44},51,37,5,3).input_hint ==
        std::array<int32_t,4>{7,5,46,34}, "partial input extent intersects output");
  const auto empty = classic_extent_geometry({60,44,67,49},51,37,0,0).input_hint;
  check(empty == std::array<int32_t,4>{51,37,51,37}, "disjoint partial extent is empty");
}

// The two origin conventions meet in exactly one place, and the direction is
// not guessable from either field's name. The worked example is the origin
// probe's: it grows by 4 on each axis and places the input 3px inside the grown
// buffer, so the buffer's own top-left is 3px outside the layer.
void the_frame_report_origin_is_the_negation_of_the_stated_one() {
  using aexcompat::render::layer_origin_from_input_origin;
  check(layer_origin_from_input_origin(3) == -3,
        "an expand that insets the input by 3 starts its buffer 3 above the layer");
  check(layer_origin_from_input_origin(0) == 0, "no inset is no displacement");
  // A crop states a negative origin (the input's corner is outside the window
  // it kept), so its buffer starts inside the layer and the report is positive.
  check(layer_origin_from_input_origin(-3) == 3,
        "a crop that kept an inner rect starts its buffer 3 inside the layer");
  // Round-tripping is what makes the direction checkable without asserting the
  // implementation against itself: whichever way the conversion runs, applying
  // it twice has to land back where it started, and applying it once must not.
  for (const int32_t stated : {3, -3, 22, -128}) {
    check(layer_origin_from_input_origin(layer_origin_from_input_origin(stated)) == stated,
          "the conversion is its own inverse");
    check(layer_origin_from_input_origin(stated) != stated,
          "and a non-zero origin does not survive it unchanged");
  }
}

// SmartFX omits Classic frame selectors and extent negotiation, but origin is
// still frame-local. A resident session reuses these buffers, so the second
// frame must start undecided even if PRE_RENDER never supplies a replacement.
void the_smart_layout_drops_extents_but_clears_stale_origins() {
  constexpr Layout smart =
      aexcompat::render_lifecycle::smart_layout(kLayout);
  check(smart.in_sequence_data == kLayout.in_sequence_data &&
            smart.out_sequence_data == kLayout.out_sequence_data &&
            smart.in_frame_data == kLayout.in_frame_data &&
            smart.out_frame_data == kLayout.out_frame_data &&
            smart.sequence_setup == kLayout.sequence_setup &&
            smart.sequence_setdown == kLayout.sequence_setdown &&
            smart.frame_setup == kLayout.frame_setup &&
            smart.frame_setdown == kLayout.frame_setdown,
        "the derived layout retains sequence and data slots");
  check(!smart.frame_selectors, "SmartFX omits the Classic frame pair");
  check(smart.out_width == 0 && smart.out_height == 0 &&
            smart.world_width == 0 && smart.world_height == 0,
        "and names no extent offsets at all");
  check(smart.out_origin == kLayout.out_origin &&
            smart.in_origin == kLayout.in_origin,
        "while preserving the frame-local origin slots");

  Buffers buffers;
  write_world_extent(buffers, 256, 144);
  const int32_t stale_origin[2]{22, 28};
  std::memcpy(buffers.output + kOutOrigin, stale_origin, sizeof(stale_origin));
  std::memcpy(buffers.input + kInOrigin, stale_origin, sizeof(stale_origin));
  g_observed = {};
  const auto frame = begin_frame(recording_hooks(), smart, buffers.input,
                                 buffers.output, nullptr, buffers.world);
  check(g_observed.calls == 0 && !frame.frame_started && frame.setup_error == 0,
        "SmartFX does not dispatch FRAME_SETUP");
  check(end_frame(recording_hooks(), smart, buffers.input, buffers.output,
                  nullptr, buffers.world, frame, 37) == 37,
        "SmartFX cleanup preserves the render error");
  check(out_extent(buffers, kOutOrigin) == 0 &&
            out_extent(buffers, kOutOrigin + 4) == 0,
        "but a SmartFX frame does not inherit out_data origin");
  int32_t in_x{}, in_y{};
  std::memcpy(&in_x, buffers.input + kInOrigin, sizeof(in_x));
  std::memcpy(&in_y, buffers.input + kInOrigin + 4, sizeof(in_y));
  check(in_x == 0 && in_y == 0,
        "and it does not inherit in_data output_origin");
}

void smart_sequence_cleanup_and_selector_order() {
  struct State { std::vector<int> selectors; int cleanup{}; } state;
  Hooks hooks{};
  hooks.context = &state;
  hooks.invoke_frame = [](void* p, int32_t s, void*, void*, void**, void*) {
    static_cast<State*>(p)->selectors.push_back(s);
    return 0;
  };
  hooks.invoke_sequence = [](void* p, int32_t s, void*, void*) {
    static_cast<State*>(p)->selectors.push_back(s);
    return s == 8 ? 73 : 0;
  };
  hooks.cleanup_aux = [](void* p) { ++static_cast<State*>(p)->cleanup; };
  for (const int error : {0, 37}) {
    state = {};
    Buffers buffers;
    const auto layout = smart_layout(kLayout);
    const auto life = begin_render(hooks, layout, buffers.input, buffers.output,
                                   nullptr, buffers.world);
    check(life.sequence_started && !life.frame_started && !life.setup_error,
          "SmartFX retains sequence setup without Classic frame setup");
    for (int frame_index = 0; frame_index < 4; ++frame_index) {
      const auto frame = begin_frame(hooks, layout, buffers.input, buffers.output,
                                     nullptr, buffers.world);
      state.selectors.push_back(23); // PRE_RENDER / SMART_RENDER are caller-owned.
      state.selectors.push_back(24);
      end_frame(hooks, layout, buffers.input, buffers.output, nullptr, buffers.world,
                 frame, 0);
    }
    check(end_render(hooks, layout, buffers.input, buffers.output, nullptr,
                       buffers.world, life, error) == (error ? error : 73),
          "sequence cleanup failure is retained after successful SmartFX render");
    check(state.selectors == std::vector<int>({5,23,24,23,24,23,24,23,24,8}) &&
              state.cleanup == 1, "SmartFX selector order and aux cleanup");
  }
}

void rgba8_depth_matches_saved_ae_words() {
  std::vector<unsigned char> rgba(256 * 4);
  for (int i = 0; i < 256; ++i)
    for (int c = 0; c < 4; ++c) rgba[i * 4 + c] = static_cast<unsigned char>(i);
  for (const int depth : {8, 16}) {
    const aexcompat::render::ImageRequest request{256, 1, 256 * depth, depth};
    std::vector<unsigned char> world(256 * depth), logical;
    check(aexcompat::render::build_argb_input(request, &rgba, logical, world.data()),
          "all 256 RGBA8 values reach native depth conversion");
    for (int i = 0; i < 256; ++i) {
      for (int c = 0; c < 4; ++c) {
        uint32_t actual{};
        std::memcpy(&actual, world.data() + i * depth + c * depth / 4, depth / 4);
        check(actual == (depth == 8 ? kAeRgba8To16[i] : kAeRgba8To32[i]),
              "native conversion equals saved AE sample word");
      }
    }
  }
}

void diagnostic_world_layout_rejects_malformed_and_preserves_state() {
  using aexcompat::render::diagnostic_world_layout;
  using aexcompat::render::parse_diagnostic_world_layout;
  check(parse_diagnostic_world_layout(
            L"v1|16|8|-3|4|2|1|7|5|1|0|8|6"),
        "a bounded diagnostic layout is accepted");
  const auto accepted = diagnostic_world_layout();
  check(accepted.enabled && accepted.input_row_padding == 16 &&
            accepted.input_padding_byte == 0x5a &&
            accepted.output_row_padding == 8 && accepted.input_origin_x == -3 &&
            accepted.input_origin_y == 4 && accepted.has_request_rect &&
            accepted.request_rect == std::array<int32_t, 4>{2, 1, 7, 5} &&
            accepted.has_extent_hint &&
            accepted.extent_hint == std::array<int32_t, 4>{1, 0, 8, 6},
        "the parsed transform reaches the worker's typed state");
  for (const wchar_t* bad : {
           L"v1|16|8|-3|4|2|1|7|5|1|0|8",
           L"v1|16|8|-3|4|2|1|7|5|1|0|8|6|0",
           L"v1|16|8|-3|4|2|1|2|5|1|0|8|6",
           L"v1|257|8|-3|4|2|1|7|5|1|0|8|6",
           L"v1|16|8|-3|4|2|1|7|5|1|0|8|6x",
           L"v2|16|8|-3|4|2|1|7|5|1|0|8|6|256",
           L"v3|16|8|-3|4|2|1|7|5|1|0|8|6|90|12",
       }) {
    check(!parse_diagnostic_world_layout(bad),
          "malformed diagnostic layout is rejected");
    check(diagnostic_world_layout().request_rect == accepted.request_rect &&
              diagnostic_world_layout().input_origin_x == accepted.input_origin_x,
          "a rejected transform cannot mutate the admitted layout");
  }
  check(parse_diagnostic_world_layout(
            L"v2|16|8|-3|4|2|1|7|5|1|0|8|6|0") &&
            diagnostic_world_layout().input_padding_byte == 0,
        "v2 diagnostic layout carries a nondefault primary padding fill");
  check(parse_diagnostic_world_layout(
            L"v2|16|8|-3|4|2|1|7|5|1|0|8|6|90") &&
            diagnostic_world_layout().input_padding_byte == accepted.input_padding_byte &&
            diagnostic_world_layout().input_row_padding == accepted.input_row_padding &&
            diagnostic_world_layout().output_row_padding == accepted.output_row_padding &&
            diagnostic_world_layout().input_origin_x == accepted.input_origin_x &&
            diagnostic_world_layout().input_origin_y == accepted.input_origin_y &&
            diagnostic_world_layout().request_rect == accepted.request_rect &&
            diagnostic_world_layout().extent_hint == accepted.extent_hint,
        "v2 with the legacy fill preserves the v1 world layout");
  check(parse_diagnostic_world_layout(
            L"v3|16|8|-3|4|2|1|7|5|1|0|8|6|90|8") &&
            diagnostic_world_layout().input_pixel_bytes == 8 &&
            diagnostic_world_layout().input_padding_byte == 90,
        "v3 carries an independent primary depth");
  diagnostic_world_layout() = {};
}

void checkpoint_capture_keeps_the_live_world_stride_and_bounds() {
  std::array<unsigned char, 72> pixels{};
  pixels.fill(0x5a);
  for (int32_t row = 0; row < 3; ++row)
    for (int32_t index = 0; index < 16; ++index)
      pixels[static_cast<std::size_t>(row) * 24 + index] =
          static_cast<unsigned char>(row * 16 + index);
  aexcompat::world_safety::EffectWorldStorage world{};
  check(aexcompat::render::prepare_world_layout(world, {4, 4, 3, 24}, pixels.data()),
        "the checkpoint fixture owns a strided world");
  const int32_t origin_x = -2, origin_y = 3;
  const std::array<int32_t, 4> extent{0, 0, 4, 3};
  std::memcpy(world.data() + 104, &origin_x, sizeof(origin_x));
  std::memcpy(world.data() + 108, &origin_y, sizeof(origin_y));
  std::memcpy(world.data() + 44, extent.data(), sizeof(extent));
  aexcompat::render::CapturedWorld captured{};
  check(aexcompat::render::capture_host_world(world, pixels.data(), pixels.size(), 4, captured),
        "capture accepts the host-owned world");
  check(captured.width == 4 && captured.height == 3 && captured.rowbytes == 24 &&
            captured.origin_x == -2 && captured.origin_y == 3 &&
            captured.extent == extent && captured.raw_argb.size() == 72 &&
            std::memcmp(captured.raw_argb.data(), pixels.data(), pixels.size()) == 0,
        "capture records the actual strided bytes and world geometry");
  HANDLE read_handle = nullptr, write_handle = nullptr;
  if (CreatePipe(&read_handle, &write_handle, nullptr, 4096)) {
    check(aexcompat::render::write_captured_world_handle(
              reinterpret_cast<uint64_t>(write_handle), captured),
          "capture writes through an already-open HANDLE");
    std::array<unsigned char, 56> header{};
    std::array<unsigned char, 72> written_pixels{};
    DWORD count = 0;
    check(ReadFile(read_handle, header.data(), header.size(), &count, nullptr) &&
              count == header.size() &&
              std::memcmp(header.data(), "AEXWRAW1", 8) == 0,
          "the handle transport has a versioned header");
    int32_t recorded_rowbytes = 0, recorded_origin_x = 0;
    uint64_t recorded_count = 0;
    std::memcpy(&recorded_rowbytes, header.data() + 20, sizeof(recorded_rowbytes));
    std::memcpy(&recorded_origin_x, header.data() + 24, sizeof(recorded_origin_x));
    std::memcpy(&recorded_count, header.data() + 48, sizeof(recorded_count));
    check(recorded_rowbytes == 24 && recorded_origin_x == -2 && recorded_count == 72,
          "the header records the live stride, origin, and byte count");
    check(ReadFile(read_handle, written_pixels.data(), written_pixels.size(), &count,
                   nullptr) && count == written_pixels.size() &&
              written_pixels == pixels,
          "the handle payload preserves all three padding rows");
    CloseHandle(read_handle);
    CloseHandle(write_handle);
  } else {
    check(false, "the capture transport pipe opens");
  }
  check(!aexcompat::render::capture_host_world(world, pixels.data() + 1, pixels.size() - 1,
                                              4, captured),
        "capture rejects a mismatched allocation base");
  check(!aexcompat::render::capture_host_world(world, pixels.data(), 71, 4, captured),
        "capture refuses a world larger than the host-owned allocation");
  const int32_t invalid_rowbytes = 15;
  std::memcpy(world.data() + 32, &invalid_rowbytes, sizeof(invalid_rowbytes));
  check(!aexcompat::render::capture_host_world(world, pixels.data(), pixels.size(), 4, captured),
        "capture rejects a short source stride");
}

}  // namespace

#ifdef AEXCOMPAT_SELFTEST_ENTRY
int AEXCOMPAT_SELFTEST_ENTRY()
#else
int main()
#endif
{
  // Primary world construction: independent pixel expectations plus the full
  // strided allocation detect wrong row starts, shortened copies, padding
  // writes and channel/depth changes. The legacy deep gradient's unused bytes
  // deliberately remain zero, not an alternative "corrected" gradient.
  for (const int32_t depth : {4, 8, 16}) {
    for (const int32_t width : {1, 2, 3, 7, 16, 65, 1919, 4096}) {
      for (const int32_t height : {1, 2, 5}) {
        for (const int32_t padding : {0, 9, 32}) {
          for (const std::size_t offset : {0u, 1u, 3u, 15u}) {
            for (const bool external : {false, true}) {
              if (!external && (width == 1 || height == 1)) continue;
              const aexcompat::render::ImageRequest request{
                  width, height, width * depth + padding, depth};
              const std::size_t pixels = static_cast<std::size_t>(width) * height;
              std::vector<unsigned char> rgba(pixels * 4);
              const unsigned char levels[] = {0, 1, 127, 128, 254, 255};
              for (std::size_t b = 0; b < rgba.size(); ++b) rgba[b] = levels[b % 6];
              const auto original_rgba = rgba;
              std::vector<unsigned char> expected_logical(pixels * depth, 0);
              std::vector<unsigned char> world(32 + offset + request.rowbytes * height + 32, 0x5A);
              auto expected_world = world;
              for (int32_t y = 0; y < height; ++y) {
                for (int32_t x = 0; x < width; ++x) {
                  const std::size_t p = static_cast<std::size_t>(y) * width + x;
                  auto* expected_pixel = expected_logical.data() + p * depth;
                  if (external) {
                    for (std::size_t c = 0; c < 4; ++c) {
                      const uint32_t value = rgba[p * 4 + (c + 3) % 4];
                      if (depth == 4) expected_pixel[c] = static_cast<unsigned char>(value);
                      if (depth == 8) {
                        const uint16_t converted = static_cast<uint16_t>(kAeRgba8To16[value]);
                        std::memcpy(expected_pixel + c * 2, &converted, 2);
                      }
                      if (depth == 16) {
                        const uint32_t converted = kAeRgba8To32[value];
                        std::memcpy(expected_pixel + c * 4, &converted, 4);
                      }
                    }
                  } else {
                    expected_pixel[0] = 255;
                    expected_pixel[1] = static_cast<unsigned char>(x * 255 / (width - 1));
                    expected_pixel[2] = static_cast<unsigned char>(y * 255 / (height - 1));
                    expected_pixel[3] = static_cast<unsigned char>((x + y) * 255 / (width + height - 2));
                  }
                  // Deliberately per-byte reference, not the row-copy mechanism.
                  for (int32_t b = 0; b < depth; ++b)
                    expected_world[32 + offset + static_cast<std::size_t>(y) * request.rowbytes +
                                   static_cast<std::size_t>(x) * depth + b] = expected_pixel[b];
                }
              }
              std::vector<unsigned char> logical{0xDA, 0xDB};
              check(aexcompat::render::build_argb_input(request, external ? &rgba : nullptr,
                        logical, world.data() + 32 + offset), "primary input construction succeeds");
              check(logical == expected_logical, "logical input channels/depth remain exact");
              check(world == expected_world, "primary world active rows, padding and guards remain exact");
              check(rgba == original_rgba, "primary RGBA source is unchanged");
            }
          }
        }
      }
    }
  }
  {
    const aexcompat::render::ImageRequest request{3, 2, 16, 4};
    std::vector<unsigned char> invalid_rgba(23, 0xAB), logical{0xDA, 0xDB};
    std::array<unsigned char, 64> world{};
    world.fill(0x5A);
    const auto before = world;
    check(!aexcompat::render::build_argb_input(request, &invalid_rgba, logical, world.data()),
          "primary input refuses a short RGBA frame");
    check(world == before && logical == std::vector<unsigned char>({0xDA, 0xDB}),
          "malformed input refusal does not write either buffer");
    check(!aexcompat::render::build_argb_input(request, nullptr, logical, nullptr),
          "primary input refuses a missing destination");
  }
  checkpoint_capture_keeps_the_live_world_stride_and_bounds();
  diagnostic_world_layout_rejects_malformed_and_preserves_state();
  frame_setup_receives_the_offered_output_extent();
  an_expanding_effect_still_overrides_what_it_was_offered();
  a_layout_without_extent_offsets_leaves_out_data_untouched();
  an_earlier_frames_answer_does_not_carry_into_the_next();
  an_origin_stated_this_frame_survives();
  a_declined_resize_is_recognised_from_either_shape();
  a_stated_origin_has_to_reach_the_output();
  the_extent_hint_uses_input_coordinates();
  the_frame_report_origin_is_the_negation_of_the_stated_one();
  the_smart_layout_drops_extents_but_clears_stale_origins();
  smart_sequence_cleanup_and_selector_order();
  rgba8_depth_matches_saved_ae_words();
  a_null_world_offers_nothing();
  a_refused_frame_setup_does_not_start_the_frame();
  if (failures == 0)
    std::printf("{\"render_lifecycle_selftest\":\"passed\"}\n");
  return failures == 0 ? 0 : 1;
}
