#include "worker_abi_offsets.hpp"
#include "worker_case_ownership.hpp"
#include "worker_drawbot_runtime.hpp"
#include "worker_pf_progress_info.hpp"

#include "worker_mask_runtime_internal.hpp"
#include "worker_pf_helper_runtime.hpp"
#include "worker_selector_dispatch.hpp"
#include "worker_ui_event_execution.hpp"
#include "worker_extended_diag.hpp"

#include <algorithm>
#include <array>
#include <atomic>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <memory>
#include <iostream>
#include <string>
#include <utility>
#include <vector>
#include <new>
#include <unordered_map>

namespace abi_contract = aexcompat::abi::x86_64_windows;
namespace abi_offsets = aexcompat::worker_abi_offsets;

namespace aexcompat::l2_detail {

// Custom-UI/Drawbot/App telemetry read and written through its owner,
// aexcompat::worker_runtime::ui_event_execution::custom_ui_telemetry()
// (issue #126 Phase D); these references keep the g_* spellings.
namespace {
auto& g_custom_ui_telemetry =
    aexcompat::worker_runtime::ui_event_execution::custom_ui_telemetry();
auto& g_drawbot_objects_created = g_custom_ui_telemetry.drawbot_objects_created;
auto& g_drawbot_objects_released = g_custom_ui_telemetry.drawbot_objects_released;
auto& g_drawbot_paint_rect_calls = g_custom_ui_telemetry.drawbot_paint_rect_calls;
auto& g_drawbot_fill_path_calls = g_custom_ui_telemetry.drawbot_fill_path_calls;
auto& g_drawbot_stroke_path_calls = g_custom_ui_telemetry.drawbot_stroke_path_calls;
auto& g_drawbot_invalid_operations = g_custom_ui_telemetry.drawbot_invalid_operations;
auto& g_drawbot_get_supplier_calls = g_custom_ui_telemetry.drawbot_get_supplier_calls;
auto& g_drawbot_get_surface_calls = g_custom_ui_telemetry.drawbot_get_surface_calls;
auto& g_drawbot_get_drawing_ref_calls = g_custom_ui_telemetry.drawbot_get_drawing_ref_calls;
auto& g_overlay_stroke_path_calls = g_custom_ui_telemetry.overlay_stroke_path_calls;
auto& g_app_get_background_color_calls = g_custom_ui_telemetry.app_get_background_color_calls;
auto& g_app_color_picker_calls = g_custom_ui_telemetry.app_color_picker_calls;
auto& g_app_invalidate_rect_calls = g_custom_ui_telemetry.app_invalidate_rect_calls;
auto& g_app_progress_dialogs_created = g_custom_ui_telemetry.app_progress_dialogs_created;
auto& g_app_progress_dialogs_disposed = g_custom_ui_telemetry.app_progress_dialogs_disposed;
auto& g_app_picker_color = g_custom_ui_telemetry.app_picker_color;
auto& g_app_invalidated_rect = g_custom_ui_telemetry.app_invalidated_rect;
auto& g_ui_coordinate_transform_calls = g_custom_ui_telemetry.ui_coordinate_transform_calls;
auto& g_render_ui_context_active = g_custom_ui_telemetry.render_ui_context_active;
auto& g_drawbot_fill_colors = g_custom_ui_telemetry.drawbot_fill_colors;
auto& g_drawbot_commands = g_custom_ui_telemetry.drawbot_commands;
auto& g_drawbot_commands_truncated = g_custom_ui_telemetry.drawbot_commands_truncated;
auto& g_surface_state_depth = g_custom_ui_telemetry.drawbot_surface_state_depth;
auto& g_surface_aa_policy = g_custom_ui_telemetry.drawbot_surface_aa_policy;

using DrawbotPathSegment =
    aexcompat::worker_runtime::ui_event_execution::DrawbotPathSegment;
using DrawbotPathSegmentKind =
    aexcompat::worker_runtime::ui_event_execution::DrawbotPathSegmentKind;
using DrawbotCommand =
    aexcompat::worker_runtime::ui_event_execution::DrawbotCommand;
using DrawbotCommandKind =
    aexcompat::worker_runtime::ui_event_execution::DrawbotCommandKind;

void record_drawbot_command(DrawbotCommand command) {
  if (g_drawbot_commands.size() >=
      aexcompat::worker_runtime::ui_event_execution::kMaxDrawbotCommands) {
    g_drawbot_commands_truncated = true;
    return;
  }
  g_drawbot_commands.push_back(std::move(command));
}

bool valid_color4(const float* color) {
  return color && std::all_of(color, color + 4, [](float value) {
    return std::isfinite(value);
  });
}

std::array<float, 4> clamp_color4(const float* color) {
  return {std::clamp(color[0], 0.0f, 1.0f), std::clamp(color[1], 0.0f, 1.0f),
          std::clamp(color[2], 0.0f, 1.0f), std::clamp(color[3], 0.0f, 1.0f)};
}
}  // namespace

// Retained custom-UI callback-ABI state (issue #126 Phase D): the opaque
// Drawbot refs and the live object table are handed to the plug-in as raw
// pointers by the Drawbot suite callbacks below, so their storage stays with
// that ABI; the plain-data counters live in
// ui_event_execution::custom_ui_telemetry(). Lifetime: process-lifetime; the
// object table is balanced by the create/release callbacks.
struct DrawbotOpaque { uint32_t tag; };
DrawbotOpaque g_drawbot_draw{0x44524157};
DrawbotOpaque g_drawbot_supplier{0x53555050};
DrawbotOpaque g_drawbot_surface{0x53555246};
enum class DrawbotObjectKind { Pen, Brush, Path };
struct DrawbotObject {
  DrawbotObjectKind kind{};
  std::array<float, 4> color{};
  std::array<float, 4> rect{};
  float pen_size{};
  uint32_t path_points{};
  std::vector<DrawbotPathSegment> segments;
};
std::unordered_map<void*, std::unique_ptr<DrawbotObject>> g_drawbot_objects;

// Retained custom-UI callback-ABI state: the event context block whose
// address is written into the PF event ABI, owned beside the callbacks that
// hand it out. Lifetime: process-lifetime, re-armed per UI dispatch.
HostUiContext g_ui_context;
HostUiContext* g_ui_context_pointer = &g_ui_context;
struct PfHelperUiContextScope {
  explicit PfHelperUiContextScope(int32_t context)
      : runtime_scope(context), previous_active(g_render_ui_context_active) {
    g_render_ui_context_active = context >= 0 && context < 3;
  }
  ~PfHelperUiContextScope() { g_render_ui_context_active = previous_active; }
  aexcompat::pf_helper::UiContextScope runtime_scope;
  bool previous_active;
};
void* enter_custom_ui_context(int32_t context) {
  return new (std::nothrow) PfHelperUiContextScope(context);
}
void leave_custom_ui_context(void* scope) {
  delete static_cast<PfHelperUiContextScope*>(scope);
}
bool custom_ui_context_stable() {
  return g_ui_context_pointer == &g_ui_context;
}
void set_custom_ui_context_tool(int32_t context) {
  aexcompat::pf_helper::set_context_tool(
      context, aexcompat::pf_helper::kExtendedToolMin);
}

int32_t __cdecl drawbot_get_supplier(void* draw, void** supplier) {
  if (draw != &g_drawbot_draw || !supplier) return 4;
  *supplier = &g_drawbot_supplier;
  ++g_drawbot_get_supplier_calls;
  return 0;
}
int32_t __cdecl drawbot_get_surface(void* draw, void** surface) {
  if (draw != &g_drawbot_draw || !surface) return 4;
  *surface = &g_drawbot_surface;
  ++g_drawbot_get_surface_calls;
  return 0;
}
int32_t new_drawbot_object(DrawbotObjectKind kind, void** output) {
  if (!output || g_drawbot_objects.size() >= 256) return 4;
  auto object = std::make_unique<DrawbotObject>();
  object->kind = kind;
  void* key = object.get();
  g_drawbot_objects.emplace(key, std::move(object));
  ++g_drawbot_objects_created;
  *output = key;
  return 0;
}
int32_t __cdecl drawbot_new_pen(void* supplier, const float* color, float size, void** pen) {
  if (supplier != &g_drawbot_supplier || !valid_color4(color) || !std::isfinite(size) || size <= 0)
    return 4;
  const int32_t error = new_drawbot_object(DrawbotObjectKind::Pen, pen);
  if (!error) {
    std::copy_n(color, 4, g_drawbot_objects[*pen]->color.begin());
    g_drawbot_objects[*pen]->pen_size = size;
  }
  return error;
}
int32_t __cdecl drawbot_new_brush(void* supplier, const float* color, void** brush) {
  if (supplier != &g_drawbot_supplier || !valid_color4(color)) return 4;
  const int32_t error = new_drawbot_object(DrawbotObjectKind::Brush, brush);
  if (!error) std::copy_n(color, 4, g_drawbot_objects[*brush]->color.begin());
  return error;
}
int32_t __cdecl drawbot_new_path(void* supplier, void** path) {
  return supplier == &g_drawbot_supplier ? new_drawbot_object(DrawbotObjectKind::Path, path) : 4;
}
int32_t __cdecl drawbot_release_object(void* object) {
  const auto found = g_drawbot_objects.find(object);
  if (found == g_drawbot_objects.end()) { ++g_drawbot_invalid_operations; return 4; }
  g_drawbot_objects.erase(found);
  ++g_drawbot_objects_released;
  return 0;
}
int32_t __cdecl drawbot_add_rect(void* path, const float* rect) {
  const auto found = g_drawbot_objects.find(path);
  if (found == g_drawbot_objects.end() || found->second->kind != DrawbotObjectKind::Path || !rect)
    return 4;
  if (!std::all_of(rect, rect + 4, [](float value) { return std::isfinite(value); }) ||
      rect[2] < 0 || rect[3] < 0 || found->second->segments.size() >= 4096) return 4;
  std::copy_n(rect, 4, found->second->rect.begin());
  found->second->segments.push_back(
      {DrawbotPathSegmentKind::Rect, {rect[0], rect[1], rect[2], rect[3], 0.0f, 0.0f}});
  return 0;
}
int32_t __cdecl drawbot_path_move_to(void* path, float x, float y) {
  const auto found = g_drawbot_objects.find(path);
  if (found == g_drawbot_objects.end() || found->second->kind != DrawbotObjectKind::Path ||
      !std::isfinite(x) || !std::isfinite(y) || found->second->path_points >= 4096 ||
      found->second->segments.size() >= 4096) return 4;
  ++found->second->path_points;
  found->second->segments.push_back(
      {DrawbotPathSegmentKind::MoveTo, {x, y, 0.0f, 0.0f, 0.0f, 0.0f}});
  return 0;
}
int32_t __cdecl drawbot_path_line_to(void* path, float x, float y) {
  const auto found = g_drawbot_objects.find(path);
  if (found == g_drawbot_objects.end() || found->second->kind != DrawbotObjectKind::Path ||
      !std::isfinite(x) || !std::isfinite(y) || found->second->path_points >= 4096 ||
      found->second->segments.size() >= 4096) return 4;
  ++found->second->path_points;
  found->second->segments.push_back(
      {DrawbotPathSegmentKind::LineTo, {x, y, 0.0f, 0.0f, 0.0f, 0.0f}});
  return 0;
}
int32_t __cdecl drawbot_path_add_curve_to(void* path, const float* pt1,
                                          const float* pt2, const float* pt3) {
  const auto found = g_drawbot_objects.find(path);
  if (found == g_drawbot_objects.end() || found->second->kind != DrawbotObjectKind::Path ||
      !pt1 || !pt2 || !pt3 || found->second->path_points >= 4096 ||
      found->second->segments.size() >= 4096) return 4;
  const std::array<float, 6> coords{pt1[0], pt1[1], pt2[0], pt2[1], pt3[0], pt3[1]};
  if (!std::all_of(coords.begin(), coords.end(), [](float v) { return std::isfinite(v); }))
    return 4;
  ++found->second->path_points;
  found->second->segments.push_back({DrawbotPathSegmentKind::CurveTo, coords});
  return 0;
}
int32_t __cdecl drawbot_path_add_arc(void* path, const float* center,
                                     float radius, float start_angle,
                                     float sweep_angle) {
  const auto found = g_drawbot_objects.find(path);
  if (found == g_drawbot_objects.end() || found->second->kind != DrawbotObjectKind::Path ||
      !center || !std::isfinite(center[0]) || !std::isfinite(center[1]) ||
      !std::isfinite(radius) || radius < 0.0f ||
      !std::isfinite(start_angle) || !std::isfinite(sweep_angle) ||
      found->second->path_points >= 4096 || found->second->segments.size() >= 4096) return 4;
  ++found->second->path_points;
  found->second->segments.push_back(
      {DrawbotPathSegmentKind::Arc, {center[0], center[1], radius, start_angle, sweep_angle, 0.0f}});
  return 0;
}
int32_t __cdecl drawbot_path_close(void* path) {
  const auto found = g_drawbot_objects.find(path);
  if (found == g_drawbot_objects.end() || found->second->kind != DrawbotObjectKind::Path ||
      found->second->segments.size() >= 4096) return 4;
  found->second->segments.push_back({DrawbotPathSegmentKind::Close, {}});
  return 0;
}
int32_t __cdecl drawbot_path_point(void* path, float x, float y) {
  return drawbot_path_line_to(path, x, y);
}
int32_t __cdecl drawbot_surface_push_state(void* surface) {
  if (surface != &g_drawbot_surface || g_surface_state_depth >= 64) return 4;
  ++g_surface_state_depth;
  return 0;
}
int32_t __cdecl drawbot_surface_pop_state(void* surface) {
  if (surface != &g_drawbot_surface || g_surface_state_depth == 0) return 4;
  --g_surface_state_depth;
  return 0;
}
int32_t __cdecl drawbot_paint_rect(void* surface, const float* color, const float* rect) {
  if (surface != &g_drawbot_surface || !valid_color4(color) || !rect ||
      !std::all_of(rect, rect + 4, [](float value) { return std::isfinite(value); }) ||
      rect[2] < 0 || rect[3] < 0) return 4;
  DrawbotCommand cmd;
  cmd.kind = DrawbotCommandKind::PaintRect;
  cmd.color = clamp_color4(color);
  cmd.rect = {rect[0], rect[1], rect[2], rect[3]};
  record_drawbot_command(std::move(cmd));
  ++g_drawbot_paint_rect_calls;
  return 0;
}
int32_t __cdecl drawbot_fill_path(void* surface, void* brush, void* path, int32_t fill_type) {
  const auto brush_it = g_drawbot_objects.find(brush), path_it = g_drawbot_objects.find(path);
  if (surface != &g_drawbot_surface || (fill_type != 0 && fill_type != 1) ||
      brush_it == g_drawbot_objects.end() || path_it == g_drawbot_objects.end() ||
      brush_it->second->kind != DrawbotObjectKind::Brush ||
      path_it->second->kind != DrawbotObjectKind::Path) return 4;
  g_drawbot_fill_colors.push_back(brush_it->second->color);
  DrawbotCommand cmd;
  cmd.kind = DrawbotCommandKind::FillPath;
  cmd.color = clamp_color4(brush_it->second->color.data());
  cmd.fill_type = fill_type;
  cmd.segments = path_it->second->segments;
  record_drawbot_command(std::move(cmd));
  ++g_drawbot_fill_path_calls;
  return 0;
}
int32_t __cdecl drawbot_stroke_path(void* surface, void* pen, void* path) {
  const auto pen_it = g_drawbot_objects.find(pen), path_it = g_drawbot_objects.find(path);
  if (surface != &g_drawbot_surface || pen_it == g_drawbot_objects.end() ||
      path_it == g_drawbot_objects.end() || pen_it->second->kind != DrawbotObjectKind::Pen ||
      path_it->second->kind != DrawbotObjectKind::Path) return 4;
  DrawbotCommand cmd;
  cmd.kind = DrawbotCommandKind::StrokePath;
  cmd.color = clamp_color4(pen_it->second->color.data());
  cmd.stroke_width = pen_it->second->pen_size;
  cmd.segments = path_it->second->segments;
  record_drawbot_command(std::move(cmd));
  ++g_drawbot_stroke_path_calls;
  return 0;
}
int32_t __cdecl drawbot_surface_set_aa(void* surface, int32_t policy) {
  if (surface != &g_drawbot_surface || policy < 0 || policy > 2) return 4;
  g_surface_aa_policy = policy;
  return 0;
}
int32_t __cdecl drawbot_surface_get_aa(void* surface, int32_t* policy) {
  if (surface != &g_drawbot_surface || !policy) return 4;
  *policy = g_surface_aa_policy;
  return 0;
}
int32_t __cdecl drawbot_surface_flush(void* surface) {
  return surface == &g_drawbot_surface ? 0 : 4;
}
int32_t __cdecl get_drawing_reference(void* context, void** drawing) {
  if (context != &g_ui_context_pointer || !drawing) return 4;
  *drawing = &g_drawbot_draw;
  ++g_drawbot_get_drawing_ref_calls;
  return 0;
}

int32_t __cdecl app_get_background_color(uint16_t* color) {
  if (!color) return 4;
  color[0] = color[1] = color[2] = 0x3030;
  ++g_app_get_background_color_calls;
  return 0;
}
int32_t __cdecl app_get_color(int16_t color_type, uint16_t* color) {
  if (!color || color_type < 0 || (color_type > 127 && (color_type < 1000 || color_type > 1004)))
    return 4;
  const uint16_t value = static_cast<uint16_t>(0x2020 + (color_type & 7) * 0x0808);
  color[0] = color[1] = color[2] = value;
  return 0;
}
int32_t __cdecl app_get_language(char* language) {
  if (!language) return 4;
  std::memcpy(language, "en_US", sizeof("en_US"));
  return 0;
}
int32_t __cdecl app_get_font_style(int16_t, char*, int16_t*, int16_t*, int16_t*) { return 4; }
int32_t __cdecl app_set_cursor(int16_t) { return 4; }
int32_t __cdecl app_is_render_engine(uint8_t* render_engine) {
  if (!render_engine) {
    if (extended_diag_enabled())
      std::cerr << "extended_diag:app_is_render_engine -> 4\n" << std::flush;
    return 4;
  }
  *render_engine = 1;  // The SDK includes no-UI hosts in render-engine semantics.
  if (extended_diag_enabled())
    std::cerr << "extended_diag:app_is_render_engine value=1 -> 0\n" << std::flush;
  return 0;
}
int32_t __cdecl app_color_picker(const char* title, const float* sample_color,
                                 int32_t, float* new_color) {
  if (!g_render_ui_context_active || !title || !sample_color || !new_color) return 4;
  // PF_PixelFloat is alpha, red, green, blue; the CLI color is RGBA.
  new_color[0] = g_app_picker_color[3];
  new_color[1] = g_app_picker_color[0];
  new_color[2] = g_app_picker_color[1];
  new_color[3] = g_app_picker_color[2];
  ++g_app_color_picker_calls;
  return 0;
}
int32_t __cdecl app_invalidate_rect(void* context, const int32_t* rect) {
  if (context != &g_ui_context_pointer || !g_render_ui_context_active) return 4;
  if (rect) std::copy_n(rect, 4, g_app_invalidated_rect.begin());
  else g_app_invalidated_rect.fill(0);
  ++g_app_invalidate_rect_calls;
  return 0;
}
int32_t __cdecl app_get_mouse(int32_t*) { return 4; }
int32_t __cdecl app_convert_local_to_global(const int32_t*, int32_t*) { return 4; }
int32_t __cdecl app_get_color_at_global_point(const int32_t*, int16_t, int16_t, float*) {
  return 4;
}
// Retained custom-UI callback-ABI state: live App progress-dialog handles
// returned to the plug-in; balanced by the create/dispose callbacks and
// counted in custom_ui_telemetry().
struct AppProgressDialog { uint32_t magic{0x50524744}; };
std::unordered_map<void*, std::unique_ptr<AppProgressDialog>> g_app_progress_dialogs;
int32_t __cdecl app_create_progress_dialog(const uint16_t* title, const uint16_t*, int32_t,
                                            void** dialog) {
  if (!title || !dialog || g_app_progress_dialogs.size() >= 32) return 4;
  auto progress = std::make_unique<AppProgressDialog>();
  void* key = progress.get();
  g_app_progress_dialogs.emplace(key, std::move(progress));
  *dialog = key;
  ++g_app_progress_dialogs_created;
  return 0;
}
int32_t __cdecl app_update_progress_dialog(void* dialog, int32_t count, int32_t total) {
  if (g_app_progress_dialogs.find(dialog) == g_app_progress_dialogs.end() || count < 0 ||
      total < 0 || (total != 0 && count > total)) return 4;
  return 0;
}
int32_t __cdecl app_dispose_progress_dialog(void* dialog) {
  if (g_app_progress_dialogs.erase(dialog) != 1) return 4;
  ++g_app_progress_dialogs_disposed;
  return 0;
}
int32_t __cdecl overlay_foreground(float* color) {
  if (!color) return 4;
  color[0] = color[1] = color[2] = 0.9f;
  color[3] = 1.0f;
  return 0;
}
int32_t __cdecl overlay_stroke_path(void* draw, void* path, int32_t) {
  const auto found = g_drawbot_objects.find(path);
  if (draw != &g_drawbot_draw || found == g_drawbot_objects.end() ||
      found->second->kind != DrawbotObjectKind::Path || found->second->path_points == 0) return 4;
  DrawbotCommand cmd;
  cmd.kind = DrawbotCommandKind::OverlayStrokePath;
  cmd.color = {0.9f, 0.9f, 0.9f, 1.0f};
  cmd.stroke_width = 1.5f;
  cmd.segments = found->second->segments;
  record_drawbot_command(std::move(cmd));
  ++g_overlay_stroke_path_calls;
  return 0;
}
int32_t __cdecl ui_transform_point(void*, void* context, int32_t, uint32_t, int32_t* point) {
  if (context != &g_ui_context_pointer || !point) return 4;
  ++g_ui_coordinate_transform_calls;
  return 0;
}
int32_t __cdecl ui_transform_point_simple(void*, void* context, int32_t* point) {
  if (context != &g_ui_context_pointer || !point) return 4;
  ++g_ui_coordinate_transform_calls;
  return 0;
}

int32_t __cdecl app_get_personal_info(char* info) {
  if (!info) {
    if (extended_diag_enabled())
      std::cerr << "extended_diag:app_get_personal_info -> 4\n" << std::flush;
    return 4;
  }
  std::memset(info, 0, 64 * 3);
  std::memcpy(info, "AEXCompat", sizeof("AEXCompat"));
  std::memcpy(info + 64, "onmokoworks", sizeof("onmokoworks"));
  std::memcpy(info + 128, "SDK fixture", sizeof("SDK fixture"));
  if (extended_diag_enabled())
    std::cerr << "extended_diag:app_get_personal_info -> 0\n" << std::flush;
  return 0;
}

// Custom-UI registration and AdvApp info-text callbacks moved from
// worker_main (issue #170); the effect identity stays in l2_main and the
// callbacks keep the C linkage worker_l2_suite_abi.hpp froze.
extern "C" {
int32_t __cdecl register_custom_ui(void*, const void*);
int32_t __cdecl adv_app_info_text(const char*, const char*);
int32_t __cdecl adv_app_info_text3(const char*, const char*, const char*);
int32_t __cdecl adv_app_info_text3_plus(const char*, const char*, const char*,
                                        const char*, const char*);
}
using CustomUiRegistration =
    aexcompat::worker_runtime::ui_event_execution::CustomUiRegistration;
extern aexcompat::worker_runtime::pf_progress_info::EffectRefObject g_effect;
namespace {
auto& g_custom_ui_registration = g_custom_ui_telemetry.registration;
auto& g_invalid_custom_ui_registrations = g_custom_ui_telemetry.invalid_custom_ui_registrations;
auto& g_register_ui_calls = g_custom_ui_telemetry.register_ui_calls;
template <typename T, std::size_t N>
T read(const std::array<std::byte, N>& bytes, std::size_t offset) {
  T value{};
  std::memcpy(&value, bytes.data() + offset, sizeof(value));
  return value;
}
}  // namespace

int32_t __cdecl register_custom_ui(void* effect_ref, const void* custom_ui_info) {
  if (effect_ref != &g_effect || !custom_ui_info) return 4;
  std::array<std::byte, 44> bytes{};
  std::memcpy(bytes.data(), custom_ui_info, bytes.size());
  CustomUiRegistration registration{
      read<uint32_t>(bytes, abi_contract::CUSTOM_UI_EVENTS_OFFSET), read<int32_t>(bytes, abi_contract::CUSTOM_UI_COMP_WIDTH_OFFSET), read<int32_t>(bytes, abi_contract::CUSTOM_UI_COMP_HEIGHT_OFFSET),
      read<int32_t>(bytes, abi_contract::CUSTOM_UI_COMP_ALIGNMENT_OFFSET), read<int32_t>(bytes, abi_contract::CUSTOM_UI_LAYER_WIDTH_OFFSET), read<int32_t>(bytes, abi_contract::CUSTOM_UI_LAYER_HEIGHT_OFFSET),
      read<int32_t>(bytes, abi_contract::CUSTOM_UI_LAYER_ALIGNMENT_OFFSET), read<int32_t>(bytes, abi_contract::CUSTOM_UI_PREVIEW_WIDTH_OFFSET), read<int32_t>(bytes, abi_contract::CUSTOM_UI_PREVIEW_HEIGHT_OFFSET),
      read<int32_t>(bytes, abi_contract::CUSTOM_UI_PREVIEW_ALIGNMENT_OFFSET)};
  const auto valid_dimension = [](int32_t value) { return value >= 0 && value <= 8192; };
  if ((registration.events & ~15u) != 0 ||
      !valid_dimension(registration.comp_width) ||
      !valid_dimension(registration.comp_height) ||
      !valid_dimension(registration.layer_width) ||
      !valid_dimension(registration.layer_height) ||
      !valid_dimension(registration.preview_width) ||
      !valid_dimension(registration.preview_height)) {
    ++g_invalid_custom_ui_registrations;
    return 4;
  }
  g_custom_ui_registration = registration;
  ++g_register_ui_calls;
  return 0;
}

namespace {

// Shared by all three info-text slots (PF_AdvAppSuite1/2 slots 6, 8 and 9):
// every one of their string arguments is declared `...Z0` in
// AE_AdvEffectSuites.h, i.e. an optional zero-terminated string that may be
// null, so a null is a legal "this line is empty" and only a string with no
// terminator in reach is a fault (issue #1280; the same reading #1055 already
// applied to PF_InfoDrawText3Plus). Particle_Playground's RENDER ends by
// drawing its "Number of particles: %d" line with the second line absent, and
// rejecting that null made the whole selector return 4.
constexpr std::size_t kInfoTextMaxBytes = 256;
constexpr std::size_t kMaxInfoTextArguments = 5;

enum class InfoTextArgumentState { absent, bounded, unterminated };

struct InfoTextArgument {
  InfoTextArgumentState state{};
  std::size_t length{};
};

struct InfoTextArguments {
  std::array<InfoTextArgument, kMaxInfoTextArguments> items{};
  // How many the slot takes, and how many were actually read. They differ
  // only when an argument was rejected.
  std::size_t total{};
  std::size_t classified{};
  bool rejected{};
};

// Classified left to right, stopping at the first argument with no terminator
// in reach. Nothing after it is read - not by the check, not by the join and
// not by the trace. That ordering is the contract the pre-#1280 `||` chain
// had, and losing it would make the diagnostic build dereference a pointer the
// plain build never touches, which is the opposite of what a diagnostic is
// for.
//
// The argument list is one `std::array` per slot, handed to both this and the
// join below, so the two cannot drift apart, and `N` is checked against the
// classification's capacity at compile time rather than silently truncated.
template <std::size_t N>
InfoTextArguments classify_info_text(const std::array<const char*, N>& arguments) {
  static_assert(N <= kMaxInfoTextArguments,
                "an info-text slot with more arguments needs a bigger "
                "kMaxInfoTextArguments, not a truncated classification");
  InfoTextArguments result;
  result.total = N;
  for (const char* text : arguments) {
    InfoTextArgument& item = result.items[result.classified];
    if (!text) {
      item = {InfoTextArgumentState::absent, 0};
    } else {
      const std::size_t length = strnlen_s(text, kInfoTextMaxBytes);
      item = {length == kInfoTextMaxBytes ? InfoTextArgumentState::unterminated
                                          : InfoTextArgumentState::bounded,
              length};
    }
    ++result.classified;
    if (item.state == InfoTextArgumentState::unterminated) {
      result.rejected = true;
      break;
    }
  }
  return result;
}

// One trace line per info-text call, because these slots are otherwise
// invisible: a plug-in that ends its render on a rejected info-text call
// reports the rejection as its own selector error and leaves nothing in the
// callback trace to point at (this is how #1280's 4 looked before the line
// existed). The per-argument shape is what distinguishes an absent line from
// an unterminated one, so it is what the line carries.
//
// Bounded, and accepted and rejected calls are bounded separately: the
// broker's extended trace keeps a fixed tail, so an effect that draws its info
// line every frame would otherwise push the fault site out of it, and it is
// the rejections that name a fault site. The info-text telemetry snapshot in
// the report carries the accepted total whatever this drops.
// The counters are `std::atomic` because the surrounding suite is reachable
// from whatever thread the plug-in calls it on, and unsynchronized access
// would be a data race whatever the hardware does with a 32-bit word. The
// decision is taken from `fetch_add`'s own previous value, so exactly one
// `status=suppressed` line is printed however many threads arrive at once.
//
// This is the diagnostic's own bookkeeping only. The report telemetry the
// same functions write is synchronized separately by ui_event_execution so
// plug-in-owned threads cannot race each other or the report (issue #1293).
constexpr uint32_t kMaxInfoTextTraces = 64;
std::atomic<uint32_t> g_info_text_traces_accepted{};
std::atomic<uint32_t> g_info_text_traces_rejected{};

// One line per call, built up and then written with a single `<<` like every
// other `extended_diag:` site, so concurrent calls will not in practice
// interleave halfway through a line that the trace's readers match on. That
// is a practical property, not a guaranteed one: the standard promises only
// that a synchronized stream is race-free, and says characters from
// concurrent inserts may still interleave.
void trace_info_text(const char* slot, const InfoTextArguments& arguments,
                     int32_t result) {
  if (!extended_diag_enabled()) return;
  std::atomic<uint32_t>& traced =
      result == 0 ? g_info_text_traces_accepted : g_info_text_traces_rejected;
  const uint32_t previous = traced.fetch_add(1);
  if (previous > kMaxInfoTextTraces) {
    // Clamp rather than let a long run keep incrementing towards a wrap.
    traced.store(kMaxInfoTextTraces + 1);
    return;
  }
  if (previous == kMaxInfoTextTraces) {
    // No `slot=` here: the cap is per result class and shared by all three
    // slots, so naming one of them would name whichever happened to arrive
    // last.
    std::cerr << "extended_diag:info_draw_text status=suppressed result=" +
                     std::to_string(result) + " after=" +
                     std::to_string(kMaxInfoTextTraces) + "\n"
              << std::flush;
    return;
  }
  std::string line = "extended_diag:info_draw_text slot=";
  line += slot;
  line += " args=";
  for (std::size_t index = 0; index < arguments.total; ++index) {
    if (index) line += ',';
    if (index >= arguments.classified) {
      line += "unread";
      continue;
    }
    switch (arguments.items[index].state) {
      case InfoTextArgumentState::absent: line += "null"; break;
      case InfoTextArgumentState::unterminated: line += "unterminated"; break;
      case InfoTextArgumentState::bounded:
        line += std::to_string(arguments.items[index].length);
        break;
    }
  }
  line += " -> ";
  line += std::to_string(result);
  line += '\n';
  std::cerr << line << std::flush;
}

// The joined telemetry line, over the same array the classification was run
// on, so the two lists cannot disagree about what the call was. Only reached
// once `classify_info_text` has said every argument is either absent or
// terminated within the bound, which is what makes reading the strings here
// safe. Absent parts are skipped rather than joined as empty, which is what
// PF_InfoDrawText3Plus has done since #1055 and is now what all three slots
// do. The join therefore records what was said, not which line said it; the
// per-argument shape is in the trace, when the trace is on.
template <std::size_t N>
std::string join_info_text(const std::array<const char*, N>& arguments) {
  std::string joined;
  for (const char* part : arguments) {
    if (!part) continue;
    if (!joined.empty()) joined += " | ";
    joined += part;
  }
  return joined;
}

// The shared body of all three slots: classify once, refuse without touching
// anything past the refusal, otherwise record and report success.
template <std::size_t N>
int32_t serve_info_text(const char* slot,
                        const std::array<const char*, N>& arguments) {
  const InfoTextArguments classified = classify_info_text(arguments);
  if (classified.rejected) {
    trace_info_text(slot, classified, 4);
    return 4;
  }
  aexcompat::worker_runtime::ui_event_execution::record_info_text(
      join_info_text(arguments));
  trace_info_text(slot, classified, 0);
  return 0;
}

}  // namespace

int32_t __cdecl adv_app_info_text(const char* first, const char* second) {
  return serve_info_text("PF_InfoDrawText",
                         std::array<const char*, 2>{first, second});
}

int32_t __cdecl adv_app_info_text3(const char* first, const char* second,
                                   const char* third) {
  return serve_info_text("PF_InfoDrawText3",
                         std::array<const char*, 3>{first, second, third});
}

// PF_InfoDrawText3Plus (PF_AdvAppSuite1/2 slot 9): three lines, where line 2 and
// line 3 each carry separate right- and left-justified halves. The info palette
// does not exist in a headless render, so this joins whatever parts were given
// into telemetry and reports success like its two-line siblings above, instead
// of leaving the slot a recorder stub that returns 4 (issue #1055). Every
// argument is declared `...Z0` in the SDK, i.e. an optional zero-terminated
// string that may be null, so none is required; only over-long strings are
// rejected. Rejecting a null the way the two/three-line variants used to
// reject their first arguments would fail effects (Environment, Overbrights)
// that leave a justification half empty.
int32_t __cdecl adv_app_info_text3_plus(const char* line1, const char* line2_jr,
                                        const char* line2_jl, const char* line3_jr,
                                        const char* line3_jl) {
  return serve_info_text(
      "PF_InfoDrawText3Plus",
      std::array<const char*, 5>{line1, line2_jr, line2_jl, line3_jr,
                                 line3_jl});
}

bool drawbot_objects_empty() { return g_drawbot_objects.empty(); }

void clear_recorded_drawbot_commands() {
  g_drawbot_commands.clear();
  g_drawbot_commands_truncated = false;
  g_surface_state_depth = 0;
  g_surface_aa_policy = 0;
}

}  // namespace aexcompat::l2_detail

// Render-worker click/draw probes and the UI context close moved from
// worker_main (issue #170); they arm the HostUiContext owned above and read
// their telemetry through the Phase D owner.
namespace aexcompat::l2_detail {

using EffectEntry = aexcompat::worker_runtime::parameter_execution::EffectEntry;
using aexcompat::worker_runtime::invoke_entry_seh;
void write_rect(void* destination, int32_t width, int32_t height);

namespace {
constexpr std::size_t kInSize = 408;
constexpr std::size_t kOutSize = 408;
constexpr std::size_t kParamSize = 176;
constexpr int32_t kEvent = 15;
auto& g_render_click_enabled = g_custom_ui_telemetry.render_click_enabled;
auto& g_render_draw_enabled = g_custom_ui_telemetry.render_draw_enabled;
auto& g_render_click_x = g_custom_ui_telemetry.render_click_x;
auto& g_render_click_y = g_custom_ui_telemetry.render_click_y;
auto& g_render_click_error = g_custom_ui_telemetry.render_click_error;
auto& g_render_click_out_flags = g_custom_ui_telemetry.render_click_out_flags;
auto& g_render_click_changed_value = g_custom_ui_telemetry.render_click_changed_value;
auto& g_render_draw_error = g_custom_ui_telemetry.render_draw_error;
auto& g_render_draw_out_flags = g_custom_ui_telemetry.render_draw_out_flags;
auto& g_render_ui_lifecycle_errors = g_custom_ui_telemetry.render_ui_lifecycle_errors;
auto& g_render_ui_context_closed = g_custom_ui_telemetry.render_ui_context_closed;

template <typename T, std::size_t N>
void write(std::array<std::byte, N>& bytes, std::size_t offset, T value) {
  std::memcpy(bytes.data() + offset, &value, sizeof(value));
}
}  // namespace

bool dispatch_render_click(EffectEntry entry, std::array<std::byte, kInSize>& input,
                           std::array<std::byte, kOutSize>& output,
                           std::vector<std::array<std::byte, kParamSize>>& definitions) {
  if (!g_render_click_enabled) return true;
  std::vector<void*> params(definitions.size());
  for (std::size_t i = 0; i < definitions.size(); ++i) params[i] = definitions[i].data();
  std::array<std::byte, 208> extra{};
  write<void*>(extra, abi_contract::EVENT_CONTEXT_OFFSET, &g_ui_context_pointer);
  g_ui_context.window_type = 2;
  const auto dispatch_lifecycle_event = [&](int32_t event_type, std::size_t result_index) {
    write<int32_t>(extra, abi_contract::EVENT_TYPE_OFFSET, event_type);
    uint32_t exception_code = 0;
    g_render_ui_lifecycle_errors[result_index] = invoke_entry_seh(entry, kEvent,
        input.data(), output.data(), params.data(), nullptr, extra.data(), &exception_code);
    if (exception_code != 0) g_render_ui_lifecycle_errors[result_index] = 512;
    return g_render_ui_lifecycle_errors[result_index] == 0;
  };
  if (!dispatch_lifecycle_event(0, 0) || !dispatch_lifecycle_event(1, 1)) return false;
  g_render_ui_context_active = true;
  write<int32_t>(extra, abi_contract::EVENT_TYPE_OFFSET, 2);
  write<uint32_t>(extra, abi_contract::EVENT_UNION_OFFSET + abi_contract::DO_CLICK_WHEN_OFFSET, 1);
  write<int32_t>(extra,
      abi_contract::EVENT_UNION_OFFSET + abi_contract::DO_CLICK_SCREEN_POINT_OFFSET + abi_offsets::kPointHorizontal, g_render_click_y);
  write<int32_t>(extra,
      abi_contract::EVENT_UNION_OFFSET + abi_contract::DO_CLICK_SCREEN_POINT_OFFSET + abi_offsets::kPointVertical, g_render_click_x);
  write<int32_t>(extra, abi_contract::EVENT_UNION_OFFSET + abi_contract::DO_CLICK_NUM_CLICKS_OFFSET, 1);
  write<int32_t>(extra, abi_contract::EVENT_EFFECT_WINDOW_OFFSET + abi_contract::EFFECT_WINDOW_INDEX_OFFSET,
      1);
  write<int32_t>(extra, abi_contract::EVENT_EFFECT_WINDOW_OFFSET + abi_contract::EFFECT_WINDOW_AREA_OFFSET,
      2);
  write_rect(extra.data() + 88, 203, 203);
  uint32_t exception_code = 0;
  g_render_click_error = invoke_entry_seh(entry, kEvent, input.data(), output.data(),
      params.data(), nullptr, extra.data(), &exception_code);
  if (exception_code != 0) g_render_click_error = 512;
  g_render_click_out_flags = read<int32_t>(extra, abi_contract::EVENT_OUT_FLAGS_OFFSET);
  g_render_click_changed_value = definitions.size() > 1 &&
      (read<uint32_t>(definitions[1], abi_contract::PARAM_UU_OFFSET) & 1u) != 0;
  return g_render_click_error == 0 && (g_render_click_out_flags & 9) == 9 &&
      g_render_click_changed_value && g_app_color_picker_calls == 1 &&
      g_app_invalidate_rect_calls == 1;
}

bool dispatch_render_draw(EffectEntry entry, std::array<std::byte, kInSize>& input,
                          std::array<std::byte, kOutSize>& output,
                          std::vector<std::array<std::byte, kParamSize>>& definitions) {
  if (!g_render_draw_enabled) return true;
  std::vector<void*> params(definitions.size());
  for (std::size_t i = 0; i < definitions.size(); ++i) params[i] = definitions[i].data();
  std::array<std::byte, 208> extra{};
  write<void*>(extra, abi_contract::EVENT_CONTEXT_OFFSET, &g_ui_context_pointer);
  g_ui_context.window_type = 2;
  const auto dispatch_lifecycle_event = [&](int32_t event_type, std::size_t result_index) {
    write<int32_t>(extra, abi_contract::EVENT_TYPE_OFFSET, event_type);
    uint32_t exception_code = 0;
    g_render_ui_lifecycle_errors[result_index] = invoke_entry_seh(entry, kEvent,
        input.data(), output.data(), params.data(), nullptr, extra.data(), &exception_code);
    if (exception_code != 0) g_render_ui_lifecycle_errors[result_index] = 512;
    return g_render_ui_lifecycle_errors[result_index] == 0;
  };
  if (!dispatch_lifecycle_event(0, 0) || !dispatch_lifecycle_event(1, 1)) return false;
  g_render_ui_context_active = true;
  write<int32_t>(extra, abi_contract::EVENT_TYPE_OFFSET, 4);
  write_rect(extra.data() + 16, 203, 203);
  write<int32_t>(extra, abi_contract::EVENT_UNION_OFFSET + abi_offsets::kDrawDepth, 32);
  uint32_t exception_code = 0;
  g_render_draw_error = invoke_entry_seh(entry, kEvent, input.data(), output.data(),
      params.data(), nullptr, extra.data(), &exception_code);
  if (exception_code != 0) g_render_draw_error = 512;
  g_render_draw_out_flags = read<int32_t>(extra, abi_contract::EVENT_OUT_FLAGS_OFFSET);
  return g_render_draw_error == 0 && (g_render_draw_out_flags & 1) != 0 &&
      (g_drawbot_paint_rect_calls + g_drawbot_fill_path_calls +
       g_drawbot_stroke_path_calls + g_overlay_stroke_path_calls) > 0 &&
      g_drawbot_objects_created == g_drawbot_objects_released &&
      drawbot_objects_empty() && g_drawbot_invalid_operations == 0;
}

bool render_draw_dispatch_enabled() {
  return g_render_draw_enabled;
}

bool render_ui_context_active() {
  return g_render_ui_context_active;
}

bool close_render_ui_context(EffectEntry entry, std::array<std::byte, kInSize>& input,
                             std::array<std::byte, kOutSize>& output,
                             std::vector<std::array<std::byte, kParamSize>>& definitions) {
  if ((!g_render_click_enabled && !g_render_draw_enabled) || !g_render_ui_context_active)
    return !g_render_click_enabled && !g_render_draw_enabled;
  std::vector<void*> params(definitions.size());
  for (std::size_t i = 0; i < definitions.size(); ++i) params[i] = definitions[i].data();
  std::array<std::byte, 208> extra{};
  write<void*>(extra, abi_contract::EVENT_CONTEXT_OFFSET, &g_ui_context_pointer);
  for (const auto [event_type, result_index] :
       std::array<std::pair<int32_t, std::size_t>, 2>{{{5, 2}, {6, 3}}}) {
    write<int32_t>(extra, abi_contract::EVENT_TYPE_OFFSET, event_type);
    uint32_t exception_code = 0;
    g_render_ui_lifecycle_errors[result_index] = invoke_entry_seh(entry, kEvent,
        input.data(), output.data(), params.data(), nullptr, extra.data(), &exception_code);
    if (exception_code != 0) g_render_ui_lifecycle_errors[result_index] = 512;
  }
  g_render_ui_context_active = false;
  for (auto& state : g_ui_context.plugin_state) state = 0;
  g_render_ui_context_closed = std::all_of(g_render_ui_lifecycle_errors.begin(),
      g_render_ui_lifecycle_errors.end(), [](int32_t error) { return error == 0; });
  return g_render_ui_context_closed;
}

}  // namespace aexcompat::l2_detail

namespace aexcompat::l2_detail {

aexcompat::worker_runtime::CaseOwnership case_drawbot_ownership() {
  aexcompat::worker_runtime::CaseOwnership result;
  for (const auto& [key, value] : g_drawbot_objects) result.emplace_back(reinterpret_cast<uintptr_t>(key), 1);
  for (const auto& [key, value] : g_app_progress_dialogs) result.emplace_back(reinterpret_cast<uintptr_t>(key), 2);
  std::sort(result.begin(), result.end());
  return result;
}
}
