// Copyright (c) AEXCompat contributors.
// Independent compiled implementation for the AEGP stream, keyframe, and
// legacy effect-stream callbacks.

#include "worker_aegp_scene_streams.hpp"

#include "worker_aegp_external_render_runtime.hpp"
#include "worker_aegp_scene.hpp"
#include "worker_aegp_scene_model.hpp"
#include "worker_aegp_scene_transaction.hpp"
#include "worker_extended_diag.hpp"
#include "worker_mask_runtime_internal.hpp"
#include "worker_parameter_runtime.hpp"

#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <iostream>
#include <iterator>
#include <string>
#include <utility>
#include <windows.h>

using aexcompat::scene_model::Identity;
using aexcompat::scene_model::ObjectKind;
using aexcompat::scene_model::ObjectSnapshot;
using aexcompat::scene_runtime::scene_runtime_state;

namespace {

SceneRuntimeState& state() noexcept { return scene_runtime_state(); }

aexcompat::scene_model::Registry& scene_registry() noexcept {
  return aexcompat::scene_model::registry();
}

void bump_render_project_timestamp() noexcept {
  scene_context()->hooks.bump_project_timestamp();
}

int32_t make_utf16_handle(
    const std::u16string& value, const char* label, void** output) {
  return scene_context()->hooks.make_utf16_handle(value, label, output);
}

auto& g_aegp_stream_acquires = state().stream_acquires;
auto& g_aegp_stream_disposes = state().stream_disposes;
auto& g_aegp_stream_value_acquires = state().stream_value_acquires;
auto& g_aegp_stream_value_disposes = state().stream_value_disposes;
auto& g_aegp_stream_sampled_selector_mask = state().stream_sampled_selector_mask;
auto& g_aegp_effect_param_name_calls = state().effect_param_name_calls;
auto& g_aegp_effect_param_value_calls = state().effect_param_value_calls;
auto& g_aegp_keyframe_count_calls = state().keyframe_count_calls;
auto& g_aegp_keyframed_stream_reports = state().keyframed_stream_reports;
auto& g_aegp_keyframe_time_calls = state().keyframe_time_calls;
auto& g_aegp_keyframe_value_calls = state().keyframe_value_calls;
auto& g_aegp_keyframe_interpolation_calls = state().keyframe_interpolation_calls;
auto& g_aegp_effect_param_union_calls = state().effect_param_union_calls;
auto& g_aegp_effect = state().effect;

// The id a borrowed handle is recorded under when its caller has none of its
// own.
//
// Only the version 2 legacy stream path substitutes it. The newer Stream
// Suite entry points (`aegp_get_new_layer_stream`,
// `aegp_get_new_effect_stream_by_index`) still hand the raw id to the
// registry, so an unregistered plug-in is refused there. That is where #909's
// evidence ends - DeepGlow2 reaches the version 2 path - and widening it
// without a plug-in that needs it would be guessing at which entry points AE
// admits an unregistered caller on.
//
// The registry refuses 0, so an unregistered caller needs some id, and
// this is the one `AEGP_RegisterWithAEGP` hands out: `register_with_aegp`
// returns a constant 1, so a registered plug-in and an unregistered one
// resolve to the same owner and neither can reach the other's handles - there
// is only the one. Should registration ever start counting, that stops being
// true and this has to become an id of its own that no plug-in is given.
constexpr int32_t kHostPossessionId = 1;

// The parameters of the plug-in this worker actually loaded.
//
// The installed-effect table below it is a compile-time list of the fixtures
// this host was built against, which no real AEX appears in. A plug-in that
// walks its own streams - DeepGlow2 asks what is plugged into its matte layer
// parameter during SmartRender - was refused because its parameters were not
// in that list (issue #909). PARAMS_SETUP already told the worker what they
// are, so that is what answers here.
//
// Indices are 1-based, matching `records[index - 1]` everywhere else in the
// worker; index 0 is the input layer and has no record.
// PF parameter types and AEGP stream types are different enumerations, and
// the records the worker keeps carry the PF one. The fixture table below was
// written with AEGP values, so a loaded plug-in's parameter has to be
// translated before it reaches `stream_value_kind` - handing the PF value
// straight through made every stream read as StreamValueKind::none and the
// stream refuse to open (issue #909).
//
// PF_Param values are from AE_Effect.h; AEGP_StreamType from AE_GeneralPlug.h,
// whose enumerators are unnumbered so the value is the ordinal: NO_DATA 0,
// ThreeD_SPATIAL 1, ThreeD 2, TwoD_SPATIAL 3, TwoD 4, OneD 5, COLOR 6, ARB 7,
// MARKER 8, LAYER_ID 9, MASK_ID 10, MASK 11, TEXT_DOCUMENT 12.
//
// PF types without a value map to AEGP NO_DATA. Loaded plug-ins still receive
// real stream references for CUSTOM/NO_DATA/group/button definitions, while
// value checkout remains unavailable. PF_Param_PATH is different: it requires
// MASK-stream support and remains unopened until that model exists (#919).
constexpr int32_t aegp_stream_type_for_param_type(int32_t param_type) noexcept {
  constexpr int32_t kAegpStreamNoData = 0;
  constexpr int32_t kAegpStreamThreeD = 2;
  constexpr int32_t kAegpStreamTwoD = 4;
  constexpr int32_t kAegpStreamOneD = 5;
  constexpr int32_t kAegpStreamColor = 6;
  constexpr int32_t kAegpStreamArb = 7;
  constexpr int32_t kAegpStreamLayerId = 9;
  switch (param_type) {
    case 0: return kAegpStreamLayerId;   // PF_Param_LAYER
    case 1:                              // PF_Param_SLIDER (obsolete)
    case 2:                              // PF_Param_FIX_SLIDER (obsolete)
    case 3:                              // PF_Param_ANGLE
    case 4:                              // PF_Param_CHECKBOX
    case 7:                              // PF_Param_POPUP
    case 10: return kAegpStreamOneD;     // PF_Param_FLOAT_SLIDER
    case 5: return kAegpStreamColor;     // PF_Param_COLOR
    case 6: return kAegpStreamTwoD;      // PF_Param_POINT
    case 11: return kAegpStreamArb;      // PF_Param_ARBITRARY_DATA
    case 18: return kAegpStreamThreeD;   // PF_Param_POINT_3D
    default: return kAegpStreamNoData;   // groups, buttons, path, NO_DATA
  }
}
// The whole table, checked at compile time. A pure function of an int is worth
// no less coverage than a runtime self-test would give it, and this one cannot
// be skipped or left unwired: ARB shipped as 10 (which is MASK_ID) because
// nothing compared the mapping against the SDK enumeration.
static_assert(aegp_stream_type_for_param_type(-1) == 0);   // PF_Param_RESERVED
static_assert(aegp_stream_type_for_param_type(0) == 9);    // LAYER -> LAYER_ID
static_assert(aegp_stream_type_for_param_type(1) == 5);    // SLIDER -> OneD
static_assert(aegp_stream_type_for_param_type(2) == 5);    // FIX_SLIDER
static_assert(aegp_stream_type_for_param_type(3) == 5);    // ANGLE
static_assert(aegp_stream_type_for_param_type(4) == 5);    // CHECKBOX
static_assert(aegp_stream_type_for_param_type(5) == 6);    // COLOR
static_assert(aegp_stream_type_for_param_type(6) == 4);    // POINT -> TwoD
static_assert(aegp_stream_type_for_param_type(7) == 5);    // POPUP
static_assert(aegp_stream_type_for_param_type(8) == 0);    // CUSTOM (obsolete)
static_assert(aegp_stream_type_for_param_type(9) == 0);    // NO_DATA
static_assert(aegp_stream_type_for_param_type(10) == 5);   // FLOAT_SLIDER
static_assert(aegp_stream_type_for_param_type(11) == 7);   // ARBITRARY_DATA
static_assert(aegp_stream_type_for_param_type(12) == 0);   // PATH (no MASK yet)
static_assert(aegp_stream_type_for_param_type(13) == 0);   // GROUP_START
static_assert(aegp_stream_type_for_param_type(14) == 0);   // GROUP_END
static_assert(aegp_stream_type_for_param_type(15) == 0);   // BUTTON
static_assert(aegp_stream_type_for_param_type(16) == 0);   // RESERVED2
static_assert(aegp_stream_type_for_param_type(17) == 0);   // RESERVED3
static_assert(aegp_stream_type_for_param_type(18) == 2);   // POINT_3D -> ThreeD

const AegpEffectParameterRecord* loaded_effect_parameter(int32_t index) {
  const auto& records = aexcompat::worker_runtime::parameters::state().records;
  if (aexcompat::l2_detail::extended_diag_enabled()) {
    const bool in_range =
        index >= 1 && static_cast<std::size_t>(index) <= records.size();
    std::cerr << "extended_diag:loaded_param index=" << index
              << " records=" << records.size() << " pf_type="
              << (in_range ? records[static_cast<std::size_t>(index - 1)].type : -1)
              << "\n" << std::flush;
  }
  if (index < 0 || static_cast<std::size_t>(index) > records.size())
    return nullptr;
  // Published through a static so the `const char*` outlives the call. One
  // live answer at a time is enough: every caller reads what it asked for
  // before asking again, and the storage is thread-local so two threads
  // asking at once do not overwrite each other.
  static thread_local std::string published_name;
  static thread_local AegpEffectParameterRecord published{};
  // Index 0 is the input layer. It carries no PARAMS_SETUP record - the
  // records are 1-based, which is why every other index reads `index - 1` -
  // but AE counts it and a plug-in asking what is plugged into its input is
  // an ordinary question. The fixture tables answer it the same way, with a
  // LAYER_ID stream whose value `aegp_get_new_stream_value_v2` fills from the
  // instance's layer.
  if (index == 0) {
    published_name = "Input";
    published.name = published_name.c_str();
    published.type = aegp_stream_type_for_param_type(0);  // PF_Param_LAYER
    published.default_value = {};
    published.writable = false;
    return &published;
  }
  const auto& record = records[static_cast<std::size_t>(index - 1)];
  published_name = record.name;
  published.name = published_name.c_str();
  published.type = aegp_stream_type_for_param_type(record.type);
  published.default_value = {record.default_value, 0.0, 0.0, 0.0};
  // Writes go through the parameter runtime's own path, not this one.
  published.writable = false;
  return &published;
}

bool loaded_effect_stream_value(
    int32_t index, std::array<std::byte, 32>& output) noexcept {
  if (index < 1) return false;
  const auto& records = aexcompat::worker_runtime::parameters::state().records;
  if (static_cast<std::size_t>(index) > records.size()) return false;
  const auto& record = records[static_cast<std::size_t>(index - 1)];
  std::array<double, 4> value{};
  switch (record.type) {
    case 0:  // PF_Param_LAYER: zero is no layer.
      break;
    case 1:   // PF_Param_SLIDER
    case 2:   // PF_Param_FIX_SLIDER
    case 4:   // PF_Param_CHECKBOX
    case 7:   // PF_Param_POPUP
    case 10:  // PF_Param_FLOAT_SLIDER
      value[0] = record.has_current ? record.current_value
                                    : record.default_value;
      break;
    case 3:  // PF_Param_ANGLE
      if (record.component_count != 1) return false;
      value[0] = record.current_components[0];
      break;
    case 5:  // PF_Param_COLOR (AEGP_ColorVal: alpha, red, green, blue)
      if (!record.has_color) return false;
      for (std::size_t channel = 0; channel < value.size(); ++channel)
        value[channel] = record.current_color[channel] / 255.0;
      break;
    case 6:  // PF_Param_POINT
      if (record.component_count != 2) return false;
      std::copy_n(record.current_components.begin(), 2, value.begin());
      break;
    case 18:  // PF_Param_POINT_3D
      if (record.component_count != 3) return false;
      std::copy_n(record.current_components.begin(), 3, value.begin());
      break;
    default:
      // Arbitrary data and valueless definitions have no bounded runtime
      // representation here. Do not publish a fabricated zero value.
      return false;
  }
  static_assert(sizeof(value) == 32);
  std::memcpy(output.data(), value.data(), sizeof(value));
  return true;
}

bool supported_transform_stream(int32_t selector) {
  return selector == 0 || selector == 1 || selector == 2 || selector == 3 ||
      selector == 4 || selector == 8 || selector == 9;
}

aexcompat::scene_model::StreamValueKind stream_value_kind(
    int32_t type) noexcept {
  using aexcompat::scene_model::StreamValueKind;
  switch (type) {
    case 2:
    case 3:
    case 4:
    case 5: return StreamValueKind::scalar;
    case 6: return StreamValueKind::color;
    // ARB is 7, not 10 - 10 is MASK_ID, which this host does not model. The
    // table read 10 for as long as no caller reached it: every fixture uses
    // 2/4/5/6/9, so the mismatch only surfaced once a loaded plug-in's
    // arbitrary-data parameter could be translated into a stream type.
    case 7: return StreamValueKind::arbitrary;
    case 9: return StreamValueKind::layer;
    default: return StreamValueKind::none;
  }
}

bool loaded_parameter_has_no_data_stream(int32_t index) noexcept {
  if (index < 1) return false;
  const auto& records = aexcompat::worker_runtime::parameters::state().records;
  if (static_cast<std::size_t>(index) > records.size()) return false;
  switch (records[static_cast<std::size_t>(index - 1)].type) {
    case 8:   // PF_Param_CUSTOM (obsolete)
    case 9:   // PF_Param_NO_DATA
    case 13:  // PF_Param_GROUP_START
    case 14:  // PF_Param_GROUP_END
    case 15:  // PF_Param_BUTTON
      return true;
    default:
      return false;
  }
}

bool effect_stream_parent_live() {
  if (!g_aegp_transform_stream.effect_param) return true;
  const std::size_t index = g_aegp_transform_stream.effect_instance_index;
  if (index >= g_aegp_effect_instances.size()) return false;
  const auto& instance = g_aegp_effect_instances[index];
  return instance.occupied &&
      instance.generation == g_aegp_transform_stream.effect_instance_generation;
}

bool publish_transform_stream(
    AegpTransformStream candidate, Identity owner, int32_t plugin_id,
    int32_t stream_type, bool keyframed, void** output) {
  const std::size_t child_count = keyframed ? 3 : 1;
  if (!output || plugin_id < 0 ||
      !scene_registry().can_create_children(owner, child_count, 1))
    return false;
  void* handle = nullptr;
  if (!scene_registry().create_child_borrowed(
          ObjectKind::stream, owner, candidate.selector,
          &g_aegp_transform_stream, u"Stream", plugin_id,
          candidate.identity, handle))
    return false;
  // This still borrows before deciding whether the type has a stream, which
  // spends a token per refusal in the pool #931 covers. Left alone because it
  // cannot refuse: the two callers pass only stream types `stream_value_kind`
  // answers (3 and 5 from the layer streams, 9/5/4/2/6 from the effect ones),
  // and `g_aegp_transform_stream.live` holds this to one at a time either way.
  // The effect-stream path had both of those the other way round, so it was
  // reordered instead.
  aexcompat::scene_model::StreamState stream_state{};
  stream_state.value_kind = stream_value_kind(stream_type);
  stream_state.dimensions =
      stream_type == 6 ? 4 : (stream_type == 2 ? 3 :
      (stream_type == 3 || stream_type == 4 ? 2 : 1));
  stream_state.temporal_dimensions = 1;
  if (stream_state.value_kind ==
          aexcompat::scene_model::StreamValueKind::none ||
      !scene_registry().initialize_stream_state(
          candidate.identity, stream_state)) {
    scene_registry().erase_tree(candidate.identity);
    return false;
  }
  candidate.handle = handle;
  if (keyframed) {
    for (std::size_t index = 0;
         index < candidate.keyframe_identities.size(); ++index) {
      if (!scene_registry().create_child(
              ObjectKind::keyframe, candidate.identity,
              static_cast<int32_t>(index), nullptr, u"Keyframe",
              candidate.keyframe_identities[index])) {
        scene_registry().erase_tree(candidate.identity);
        return false;
      }
      aexcompat::scene_model::KeyframeState key{};
      key.time_value = index == 0 ? 0 : 60;
      key.time_scale = 30;
      key.in_interpolation = index == 0 ? 1 : 3;
      key.out_interpolation = key.in_interpolation;
      key.temporal_in[0] = {0.0, 33.333333333333336};
      key.temporal_out[0] = {0.0, 33.333333333333336};
      if (!scene_registry().initialize_keyframe_state(
              candidate.keyframe_identities[index], key)) {
        scene_registry().erase_tree(candidate.identity);
        return false;
      }
    }
  }
  g_aegp_transform_stream = candidate;
  ++g_aegp_stream_acquires;
  *output = handle;
  return true;
}

bool resolve_transform_stream(void* handle, ObjectSnapshot& resolved,
                              int32_t plugin_id = 0) {
  const auto policy = plugin_id > 0
      ? AbiPossessionPolicy::explicit_plugin_id
      : AbiPossessionPolicy::possessed_borrowed_handle;
  const bool valid = resolve_with_possession_policy(
      handle, ObjectKind::stream, policy, plugin_id, resolved);
  return valid && g_aegp_transform_stream.live &&
      g_aegp_transform_stream.handle == handle &&
      g_aegp_transform_stream.identity == resolved.identity &&
      effect_stream_parent_live();
}

bool valid_amount_keyframe(void* stream, int32_t index) {
  ObjectSnapshot resolved{};
  return resolve_transform_stream(stream, resolved) &&
      g_aegp_transform_stream.effect_param && g_aegp_transform_stream.selector == 1 &&
      g_aegp_transform_stream.effect_instance_index == 0 &&
      index >= 0 && index < 2 &&
      g_aegp_transform_stream.keyframe_identities[
          static_cast<std::size_t>(index)] != Identity{};
}

}  // namespace

const AegpEffectParameterRecord* find_effect_parameter(
    const AegpEffectInstance& instance, int32_t index) {
  const int32_t key = instance.installed_key;
  if (aexcompat::l2_detail::extended_diag_enabled())
    std::cerr << "extended_diag:find_param key=" << key << " index=" << index
              << " loaded=" << instance.loaded_plugin << "\n" << std::flush;
  // Whose parameters these are is a property of the instance, not of the key.
  // Slot 0 is seeded with the probe's key at scene start and
  // `AEGP_GetNewEffectForEffect` hands that same slot to the loaded plug-in,
  // so a key check alone answers a 159-parameter effect out of a
  // five-parameter fixture table (issue #909).
  if (instance.loaded_plugin) return loaded_effect_parameter(index);
  const auto* effect = find_installed_effect(key);
  // A key the compile-time table does not carry is not a fixture either.
  if (!effect) return loaded_effect_parameter(index);
  // A fixture answers within its own declared parameter count and no further.
  // `aegp_get_effect_num_param_streams_v2` reports that count, and the arrays
  // below are sized to it, so letting an index past it fall through would both
  // contradict the reported count and index those arrays out of range.
  if (index < 0 || index >= effect->parameter_count) return nullptr;
  if (key == kAegpInstalledEffects[0].key)
    return &kAegpProbeParameters[static_cast<std::size_t>(index)];
  if (key == kAegpInstalledEffects[1].key || key == kAegpInstalledEffects[2].key)
    return &kAegpLevelsParameters[static_cast<std::size_t>(index)];
  return loaded_effect_parameter(index);
}

int32_t __cdecl aegp_get_effect_num_param_streams_v2(void* effect, int32_t* count) {
  const auto* instance = resolve_effect_instance(effect);
  if (!instance || !count) return 4;
  const auto* installed = instance->loaded_plugin
      ? nullptr : find_installed_effect(instance->installed_key);
  if (installed) {
    *count = installed->parameter_count;
    return 0;
  }
  // A real loaded plug-in, whose parameters are the ones
  // `find_effect_parameter` answers from. Refusing here left the ordinary
  // walk - ask how many, then open each - stopping at its first call even
  // though every stream it would have asked for is now openable (issue #909).
  const auto& records = aexcompat::worker_runtime::parameters::state().records;
  // The count is `records.size() + 1` because AE counts the input layer, which
  // has no record of its own and sits at index 0. `loaded_effect_parameter`
  // answers that index too, so a walk over `0..count-1` matches what opens -
  // including valueless definitions. PATH remains the one declared parameter
  // kind in this range that cannot open until MASK streams are implemented.
  *count = static_cast<int32_t>(records.size()) + 1;
  return 0;
}

int32_t __cdecl aegp_get_new_layer_stream(
    int32_t plugin_id, void* layer, int32_t selector, void** stream) {
  ObjectSnapshot layer_identity{};
  const bool dynamic_camera =
      resolve_scene_layer(layer, layer_identity) &&
      state().dynamic_camera_live &&
      layer_identity.identity == state().dynamic_camera_identity;
  if (plugin_id < 0 || !resolve_scene_layer(layer, layer_identity) || !stream ||
      layer_identity.identity.project_id != 1 ||
      (!(dynamic_camera && selector == 11) &&
       !supported_transform_stream(selector)) ||
      g_aegp_transform_stream.live)
    return 4;
  AegpTransformStream candidate{};
  candidate.selector = selector;
  candidate.layer = layer;
  candidate.effect_param = false;
  candidate.live = true;
  candidate.value_live = false;
  candidate.owner_plugin_id = plugin_id;
  const int32_t type = selector == 11 ? 5 :
      (selector <= 2 ? 3 : 5);
  return publish_transform_stream(
      candidate, layer_identity.identity, plugin_id, type, false, stream)
      ? 0 : 4;
}

int32_t __cdecl aegp_get_new_effect_stream_by_index(
    int32_t plugin_id, void* effect, int32_t index, void** stream) {
  std::size_t instance_index = 0;
  const auto* instance = resolve_effect_instance(effect, plugin_id, &instance_index);
  if (plugin_id < 0 || !instance ||
      index < 0 || index > 4 || !stream || g_aegp_transform_stream.live) return 4;
  ObjectSnapshot effect_identity{};
  if (!scene_registry().resolve_possessed(
          effect, ObjectKind::effect, plugin_id, effect_identity))
    return 4;
  AegpTransformStream candidate{};
  candidate.selector = index;
  candidate.layer = instance->layer;
  candidate.effect_param = true;
  candidate.live = true;
  candidate.value_live = false;
  candidate.effect_instance_index = static_cast<uint32_t>(instance_index);
  candidate.effect_instance_generation = instance->generation;
  candidate.owner_plugin_id = plugin_id;
  const int32_t type = index == 0 ? 9 : (index == 1 ? 5 :
      (index == 2 ? 4 : (index == 3 ? 2 : 6)));
  const bool keyframed = index == 1 && instance_index == 0;
  return publish_transform_stream(
      candidate, effect_identity.identity, plugin_id, type, keyframed,
      stream) ? 0 : 4;
}

int32_t __cdecl aegp_get_effect_num_param_streams_v6(void* effect, int32_t* count) {
  const auto* instance = resolve_effect_instance(effect);
  if (!instance || !count) return 4;
  // Same answer as the version 2 entry point, for the same reason: keying on
  // `installed_key` alone had this one saying 5 for the very handle the other
  // said `records.size() + 1` for, because slot 0 keeps the probe's key after
  // the loaded plug-in takes it (issue #909).
  if (instance->loaded_plugin) {
    *count = static_cast<int32_t>(
                 aexcompat::worker_runtime::parameters::state().records.size()) + 1;
    return 0;
  }
  if (instance->installed_key != kAegpInstalledEffects[0].key) return 4;
  *count = kAegpInstalledEffects[0].parameter_count;
  return 0;
}

int32_t __cdecl aegp_get_stream_type(void* stream, int32_t* type) {
  if (aexcompat::l2_detail::find_stream(stream))
    return aexcompat::l2_detail::get_stream_type(stream, type);
  ObjectSnapshot resolved{};
  if (!type || !resolve_transform_stream(stream, resolved))
    return 4;
  if (g_aegp_transform_stream.effect_param) {
    switch (g_aegp_transform_stream.selector) {
      case 0: *type = 9; break;
      case 1: *type = 5; break;
      case 2: *type = 4; break;
      case 3: *type = 2; break;
      case 4: *type = 6; break;
      default: return 4;
    }
  } else {
    *type = g_aegp_transform_stream.selector == 11 ? 5 :
        (g_aegp_transform_stream.selector <= 2 ? 3 : 5);
  }
  return 0;
}

int32_t __cdecl aegp_get_stream_num_keyframes(void* stream, int32_t* count) {
  if (aexcompat::l2_detail::find_stream(stream))
    return aexcompat::l2_detail::get_stream_num_keyframes(stream, count);
  ObjectSnapshot resolved{};
  if (!count || !resolve_transform_stream(stream, resolved))
    return 4;
  ++g_aegp_keyframe_count_calls;
  if (g_aegp_transform_stream.effect_param && g_aegp_transform_stream.selector == 1 &&
      g_aegp_transform_stream.effect_instance_index == 0) {
    *count = 2;
    ++g_aegp_keyframed_stream_reports;
  } else {
    *count = 0;
  }
  return 0;
}

int32_t __cdecl aegp_get_keyframe_time(
    void* stream, int32_t index, int32_t time_mode, AegpTime* time) {
  if (aexcompat::l2_detail::find_stream(stream))
    return aexcompat::l2_detail::get_keyframe_time(
        stream, index, static_cast<int16_t>(time_mode),
        reinterpret_cast<aexcompat::l2_detail::HostTime*>(time));
  if (!valid_amount_keyframe(stream, index) || time_mode != 1 || !time) return 4;
  ObjectSnapshot key{};
  if (!scene_registry().snapshot(
          g_aegp_transform_stream.keyframe_identities[
              static_cast<std::size_t>(index)],
          key))
    return 4;
  *time = {key.keyframe.time_value, key.keyframe.time_scale};
  ++g_aegp_keyframe_time_calls;
  return 0;
}

int32_t __cdecl aegp_get_keyframe_time_v4(
    void* stream, int32_t index, int16_t time_mode, AegpTime* time) {
  return aegp_get_keyframe_time(
      stream, index, static_cast<int32_t>(time_mode), time);
}

int32_t __cdecl aegp_get_new_keyframe_value(
    int32_t plugin_id, void* stream, int32_t index, AegpStreamValue* value) {
  if (aexcompat::l2_detail::find_stream(stream))
    return aexcompat::l2_detail::get_new_keyframe_value(
        plugin_id, stream, index,
        reinterpret_cast<aexcompat::l2_detail::StreamValue*>(value));
  if (plugin_id < 0 || !valid_amount_keyframe(stream, index) || !value ||
      g_aegp_transform_stream.value_live) return 4;
  ObjectSnapshot stream_identity{};
  if (!resolve_transform_stream(stream, stream_identity, plugin_id) ||
      !scene_registry().create_child(
          ObjectKind::value,
          g_aegp_transform_stream.keyframe_identities[
              static_cast<std::size_t>(index)],
          index, value,
          u"Keyframe Value", g_aegp_transform_stream.value_identity))
    return 4;
  *value = {};
  value->stream = stream;
  const double amount = index == 0 ? 10.0 : 90.0;
  std::memcpy(value->value.data(), &amount, sizeof(amount));
  g_aegp_transform_stream.value_live = true;
  ++g_aegp_stream_value_acquires;
  ++g_aegp_keyframe_value_calls;
  return 0;
}

int32_t __cdecl aegp_get_keyframe_interpolation(
    void* stream, int32_t index, int32_t* in_type, int32_t* out_type) {
  if (aexcompat::l2_detail::find_stream(stream))
    return aexcompat::l2_detail::get_keyframe_interpolation(
        stream, index, in_type, out_type);
  if (!valid_amount_keyframe(stream, index) || !in_type || !out_type) return 4;
  ObjectSnapshot key{};
  if (!scene_registry().snapshot(
          g_aegp_transform_stream.keyframe_identities[
              static_cast<std::size_t>(index)],
          key))
    return 4;
  *in_type = key.keyframe.in_interpolation;
  *out_type = key.keyframe.out_interpolation;
  ++g_aegp_keyframe_interpolation_calls;
  return 0;
}

int32_t __cdecl aegp_get_new_stream_value(
    int32_t plugin_id, void* stream, int32_t, const AegpTime* time,
    uint8_t, AegpStreamValue* value) {
  if (aexcompat::l2_detail::find_stream(stream))
    return aexcompat::l2_detail::get_new_stream_value(
        plugin_id, stream, 0,
        reinterpret_cast<const aexcompat::l2_detail::HostTime*>(time), 0,
        reinterpret_cast<aexcompat::l2_detail::StreamValue*>(value));
  ObjectSnapshot stream_identity{};
  if (plugin_id < 0 ||
      !resolve_transform_stream(stream, stream_identity, plugin_id) ||
      g_aegp_transform_stream.value_live || !time ||
      time->scale == 0 || !value) return 4;
  Identity value_identity{};
  if (g_aegp_transform_stream.effect_param &&
      (g_aegp_transform_stream.selector < 0 ||
       g_aegp_transform_stream.selector > 4))
    return 4;
  if (!scene_registry().create_child(
          ObjectKind::value, stream_identity.identity, 0, value,
          u"Stream Value", value_identity))
    return 4;
  value->stream = stream;
  value->value.fill(std::byte{});
  double components[2]{};
  if (g_aegp_transform_stream.effect_param) {
    const int32_t selector = g_aegp_transform_stream.selector;
    const auto& instance =
        g_aegp_effect_instances[g_aegp_transform_stream.effect_instance_index];
    if (selector == 0) {
      ObjectSnapshot input_layer{};
      int32_t layer_id = 0;
      if (!resolve_scene_layer(instance.layer, input_layer) ||
          input_layer.identity.object_id > INT32_MAX) {
        scene_registry().erase_tree(value_identity);
        return 4;
      }
      layer_id = static_cast<int32_t>(input_layer.identity.object_id);
      std::memcpy(
          value->value.data(), &layer_id, sizeof(layer_id));
    } else {
      std::memcpy(
          value->value.data(), instance.parameter_values[selector - 1].data(),
          sizeof(instance.parameter_values[selector - 1]));
    }
    ++g_aegp_effect_param_value_calls;
  } else switch (g_aegp_transform_stream.selector) {
    case 1: components[0] = 320.0; components[1] = 180.0; break;
    case 2: components[0] = 100.0; components[1] = 100.0; break;
    case 4: components[0] = 100.0; break;
    case 11:
      components[0] = state().dynamic_camera_zoom;
      break;
    default: break;
  }
  if (!g_aegp_transform_stream.effect_param)
    std::memcpy(value->value.data(), components, sizeof(components));
  g_aegp_transform_stream.value_live = true;
  g_aegp_transform_stream.value_identity = value_identity;
  if (!g_aegp_transform_stream.effect_param)
    g_aegp_stream_sampled_selector_mask |= 1u << g_aegp_transform_stream.selector;
  ++g_aegp_stream_value_acquires;
  return 0;
}

int32_t __cdecl aegp_get_stream_name(
    int32_t plugin_id, void* stream, uint8_t, void** name_handle) {
  ObjectSnapshot resolved{};
  if (plugin_id < 0 ||
      !resolve_transform_stream(stream, resolved, plugin_id) ||
      !g_aegp_transform_stream.effect_param || !name_handle)
    return 4;
  *name_handle = nullptr;
  std::u16string name;
  switch (g_aegp_transform_stream.selector) {
    case 0: name = u"Input"; break;
    case 1: name = u"Amount"; break;
    case 2: name = u"Center"; break;
    case 3: name = u"Vector"; break;
    case 4: name = u"Tint"; break;
    default: return 4;
  }
  if (make_utf16_handle(name, "effect parameter name", name_handle) != 0) return 4;
  ++g_aegp_effect_param_name_calls;
  return 0;
}

int32_t __cdecl aegp_set_effect_stream_value(
    int32_t plugin_id, void* stream, AegpStreamValue* value) {
  aexcompat::scene_transaction::MutationLock mutation_lock;
  ObjectSnapshot stream_identity{};
  // A write still names its caller. `resolve_transform_stream` drops to the
  // borrowed-handle policy for id 0, which asks only that *somebody* possesses
  // the handle - fine for the reads that admitting 0 was about (issue #909),
  // not for a mutation, where it would let a caller write through a stream
  // another id opened. Nothing observed needs an id-0 write.
  if (plugin_id <= 0 ||
      !resolve_transform_stream(stream, stream_identity, plugin_id) || !value ||
      value->stream != stream || !g_aegp_transform_stream.value_live ||
      !g_aegp_transform_stream.effect_param) return 4;
  const int32_t selector = g_aegp_transform_stream.selector;
  if (selector < 1 || selector > 4 ||
      (selector == 1 && g_aegp_transform_stream.effect_instance_index == 0)) return 4;
  std::array<double, 4> candidate{};
  std::memcpy(candidate.data(), value->value.data(), sizeof(candidate));
  for (int32_t index = 0; index < selector; ++index)
    if (!std::isfinite(candidate[static_cast<std::size_t>(index)])) return 4;
  auto candidate_instances = g_aegp_effect_instances;
  candidate_instances[g_aegp_transform_stream.effect_instance_index]
      .parameter_values[selector - 1] = candidate;
  aexcompat::scene_transaction::AtomicSceneTransaction transaction(
      scene_registry(), stream_identity.identity.project_id,
      &aexcompat::aegp_external_render_runtime::project_generation,
      std::move(mutation_lock));
  if (!transaction.stage() || !transaction.validate(true)) return 4;
  return transaction.commit(
      [&]() noexcept {
        g_aegp_effect_instances = candidate_instances;
        return true;
      },
      []() noexcept { bump_render_project_timestamp(); }) ? 0 : 4;
}

int32_t __cdecl aegp_dispose_stream_value(AegpStreamValue* value) {
  if (value && aexcompat::l2_detail::find_stream(value->stream))
    return aexcompat::l2_detail::dispose_stream_value(
        reinterpret_cast<aexcompat::l2_detail::StreamValue*>(value));
  ObjectSnapshot stream_identity{};
  ObjectSnapshot value_identity{};
  ObjectSnapshot value_owner{};
  Identity value_id{};
  if (!value ||
      !resolve_transform_stream(value->stream, stream_identity) ||
      !g_aegp_transform_stream.value_live ||
      !scene_registry().identity_for_legacy(
          value, ObjectKind::value, value_id) ||
      !scene_registry().snapshot(value_id, value_identity) ||
      value_identity.identity != g_aegp_transform_stream.value_identity ||
      (value_identity.owner != stream_identity.identity &&
       (!scene_registry().snapshot(value_identity.owner, value_owner) ||
        value_owner.identity.kind != ObjectKind::keyframe ||
        value_owner.owner != stream_identity.identity)) ||
      !scene_registry().erase_tree(value_identity.identity))
    return 4;
  value->stream = nullptr;
  g_aegp_transform_stream.value_live = false;
  g_aegp_transform_stream.value_identity = {};
  ++g_aegp_stream_value_disposes;
  return 0;
}

int32_t __cdecl aegp_dispose_stream(void* stream) {
  if (aexcompat::l2_detail::find_stream(stream))
    return aexcompat::l2_detail::dispose_stream(stream);
  ObjectSnapshot resolved{};
  if (!resolve_transform_stream(stream, resolved) ||
      g_aegp_transform_stream.value_live ||
      !scene_registry().erase_tree(resolved.identity))
    return 4;
  g_aegp_transform_stream = {};
  g_aegp_transform_stream.selector = -1;
  ++g_aegp_stream_disposes;
  return 0;
}

// Legacy AEGP effect stream (v2) and effect-param-union (v3) callbacks moved
// from worker_main (issue #170); their slot storage already lives in
// scene_runtime_state(), and worker_main's suite tables keep resolving them
// through its own cross-TU declarations.
namespace aexcompat::l2_detail {

namespace {

constexpr std::size_t kParamSize = 176;

AegpLegacyEffectStream* legacy_effect_stream(void* stream) {
  ObjectSnapshot resolved{};
  int32_t possession_id = 0;
  if (!scene_registry().resolve(stream, ObjectKind::stream, resolved) ||
      !scene_registry().possession(
          stream, ObjectKind::stream, possession_id) ||
      resolved.local_index < 0 ||
      static_cast<std::size_t>(resolved.local_index) >=
          g_aegp_legacy_effect_streams.size())
    return nullptr;
  auto& value = g_aegp_legacy_effect_streams[
      static_cast<std::size_t>(resolved.local_index)];
  return value.live && value.handle == stream &&
      value.identity == resolved.identity &&
      value.owner_plugin_id == possession_id ? &value : nullptr;
}

bool legacy_effect_stream_parent_live(const AegpLegacyEffectStream& stream) {
  if (stream.effect_instance_index >= g_aegp_effect_instances.size()) return false;
  const auto& instance = g_aegp_effect_instances[stream.effect_instance_index];
  ObjectSnapshot resolved{};
  return instance.occupied &&
      instance.generation == stream.effect_instance_generation &&
      scene_registry().snapshot(stream.identity, resolved) &&
      resolved.owner == instance.identity;
}

}  // namespace

int32_t __cdecl aegp_get_new_effect_stream_by_index_v2(
    int32_t plugin_id, void* effect, int32_t index, void** stream) {
  std::size_t instance_index = 0;
  const auto* instance = resolve_effect_instance(effect, plugin_id, &instance_index);
  const auto* parameter = instance
      ? find_effect_parameter(*instance, index) : nullptr;
  ObjectSnapshot effect_identity{};
  bool possessed = scene_registry().resolve_possessed(
      effect, ObjectKind::effect, plugin_id, effect_identity);
  // The PF-interface handle is not a registry-borrowed one, so possession
  // has to be read off the instance it names (issue #909).
  if (!possessed && instance && effect == &g_aegp_effect && g_aegp_effect_live &&
      ensure_effect_identity(instance_index)) {
    effect_identity = ObjectSnapshot{};
    if (scene_registry().snapshot(
            g_aegp_effect_instances[instance_index].identity, effect_identity))
      possessed = true;
  }
  if (aexcompat::l2_detail::extended_diag_enabled())
    std::cerr << "extended_diag:effect_stream index=" << index
              << " plugin_id=" << plugin_id
              << " instance=" << (instance != nullptr)
              << " stream=" << (stream != nullptr)
              << " parameter=" << (parameter != nullptr)
              << " possessed=" << possessed << "\n" << std::flush;
  if (plugin_id < 0 || !instance || !stream || !parameter || !possessed ||
      g_aegp_legacy_effect_stream_generation == UINT32_MAX)
    return 4;
  const auto free_slot = std::find_if(g_aegp_legacy_effect_streams.begin(),
      g_aegp_legacy_effect_streams.end(), [](const auto& value) { return !value.live; });
  if (free_slot == g_aegp_legacy_effect_streams.end()) return 4;
  auto& value = *free_slot;
  const std::size_t slot = static_cast<std::size_t>(
      std::distance(g_aegp_legacy_effect_streams.begin(), free_slot));
  // Decide whether there is a stream to open before asking the registry to
  // borrow one. A borrowed token is drawn from a fixed pool of 128 that
  // nothing returns - `erase_tree` marks the lease dead but does not give the
  // slot back - so borrowing and then refusing spent one per refusal. The
  // ordinary walk over a real plug-in's parameters hits every group marker it
  // declares, and DeepGlow2 declares enough of them that a single walk over
  // its 159 would have drained the pool for the rest of the worker's life
  // (#931).
  aexcompat::scene_model::StreamState stream_state{};
  stream_state.value_kind = stream_value_kind(parameter->type);
  if (stream_state.value_kind == aexcompat::scene_model::StreamValueKind::none &&
      instance->loaded_plugin && loaded_parameter_has_no_data_stream(index))
    stream_state.value_kind = aexcompat::scene_model::StreamValueKind::no_data;
  stream_state.dimensions = parameter->type == 6 ? 4 :
      (parameter->type == 2 ? 3 : (parameter->type == 4 ? 2 : 1));
  stream_state.temporal_dimensions = 1;
  if (stream_state.value_kind == aexcompat::scene_model::StreamValueKind::none)
    return 4;
  Identity identity{};
  void* published = nullptr;
  // A borrowed handle has to name an owner, and the registry refuses 0 for
  // one: an object nobody possesses is exactly what its ownership checks
  // exist to reject. An unregistered plug-in has no id of its own to give,
  // so the host's stands in - this worker hosts one plug-in, so "possessed by
  // the host" and "possessed by that plug-in" name the same thing, and every
  // later check compares against what is recorded here rather than against
  // what the caller says. Without this the whole walk #909 opened up ended at
  // its last step, with `AEGP_GetNewEffectStreamByIndex` returning 4 for the
  // one caller that needed it.
  const int32_t owner_id = plugin_id == 0 ? kHostPossessionId : plugin_id;
  if (!scene_registry().create_child_borrowed(
          ObjectKind::stream, effect_identity.identity,
          static_cast<int32_t>(slot), &value, u"Effect Stream",
          owner_id, identity, published))
    return 4;
  const uint32_t generation = ++g_aegp_legacy_effect_stream_generation;
  value.param_index = index;
  value.live = true;
  value.hidden = false;
  value.value_live = false;
  value.effect_instance_index = static_cast<uint32_t>(instance_index);
  value.effect_instance_generation = instance->generation;
  value.generation = generation;
  value.owner_plugin_id = owner_id;
  value.identity = identity;
  value.handle = published;
  if (!scene_registry().initialize_stream_state(identity, stream_state)) {
    scene_registry().erase_tree(identity);
    value = {};
    return 4;
  }
  ++g_aegp_stream_acquires;
  *stream = published;
  // The line above reports what was true before the registry was asked, so it
  // says nothing about whether the stream opened. Saying so separately kept a
  // refusal at the last step - the registry declining to borrow for an
  // unregistered id - looking like a success for as long as nobody read past
  // the first line.
  if (aexcompat::l2_detail::extended_diag_enabled())
    std::cerr << "extended_diag:effect_stream_opened index=" << index
              << " owner=" << owner_id << "\n" << std::flush;
  return 0;
}

int32_t __cdecl aegp_get_loaded_stream_num_keyframes_v4(
    void* stream, int32_t* count) {
  auto* value = legacy_effect_stream(stream);
  if (!value)
    return ::aegp_get_stream_num_keyframes(stream, count);
  if (!legacy_effect_stream_parent_live(*value) || !count) return 4;
  const auto* source =
      aexcompat::worker_runtime::parameters::timeline(value->param_index);
  if (source && !source->keys.empty()) return 4;
  *count = 0;
  return 0;
}

int32_t __cdecl aegp_get_stream_name_v2(void* stream, uint8_t, char* name) {
  auto* value = legacy_effect_stream(stream);
  if (!value || !legacy_effect_stream_parent_live(*value) || !name) return 4;
  const auto& instance = g_aegp_effect_instances[value->effect_instance_index];
  const auto* parameter = find_effect_parameter(instance, value->param_index);
  if (!parameter) return 4;
  // AEGP_MAX_STREAM_NAME_SIZE is PF_MAX_EFFECT_PARAM_NAME_LEN + 1 = 32, and
  // the caller's buffer is that size. A fixture name is a short literal, but a
  // loaded plug-in's is whatever `add_param` read out of its PF_ParamDef, and
  // that is `strnlen_s(name, 32)` - a name field with no terminator yields 32
  // characters, one more than `strcpy` may write here. Truncate instead.
  constexpr std::size_t kAegpMaxStreamNameSize = 32;
  const std::size_t length =
      strnlen_s(parameter->name, kAegpMaxStreamNameSize - 1);
  std::memcpy(name, parameter->name, length);
  name[length] = '\0';
  return 0;
}

int32_t __cdecl aegp_get_stream_name_v4(
    int32_t plugin_id, void* stream, uint8_t, void** name_handle) {
  auto* value = legacy_effect_stream(stream);
  if (plugin_id < 0 || !value ||
      (plugin_id != 0 && plugin_id != value->owner_plugin_id) ||
      !legacy_effect_stream_parent_live(*value) || !name_handle)
    return 4;
  *name_handle = nullptr;
  const auto& instance =
      g_aegp_effect_instances[value->effect_instance_index];
  const auto* parameter = find_effect_parameter(instance, value->param_index);
  if (!parameter) return 4;
  constexpr std::size_t kAegpMaxStreamNameSize = 32;
  const std::size_t length =
      strnlen_s(parameter->name, kAegpMaxStreamNameSize - 1);
  std::u16string name;
  if (length != 0) {
    const int required = MultiByteToWideChar(
        CP_UTF8, MB_ERR_INVALID_CHARS, parameter->name,
        static_cast<int>(length), nullptr, 0);
    if (required <= 0) return 4;
    std::wstring converted(static_cast<std::size_t>(required), L'\0');
    if (MultiByteToWideChar(
            CP_UTF8, MB_ERR_INVALID_CHARS, parameter->name,
            static_cast<int>(length), converted.data(), required) != required)
      return 4;
    static_assert(sizeof(wchar_t) == sizeof(char16_t));
    name.assign(
        reinterpret_cast<const char16_t*>(converted.data()),
        reinterpret_cast<const char16_t*>(converted.data()) + converted.size());
  }
  return make_utf16_handle(name, "effect parameter name", name_handle) == 0
      ? 0 : 4;
}

int32_t __cdecl aegp_get_stream_type_v2(void* stream, int32_t* type) {
  auto* value = legacy_effect_stream(stream);
  if (!value || !legacy_effect_stream_parent_live(*value) || !type) return 4;
  const auto& instance = g_aegp_effect_instances[value->effect_instance_index];
  const auto* parameter = find_effect_parameter(instance, value->param_index);
  if (!parameter) return 4;
  *type = parameter->type;
  return 0;
}

int32_t __cdecl aegp_get_new_stream_value_v2(
    int32_t plugin_id, void* stream, int32_t, const AegpTime* time,
    uint8_t, AegpStreamValue* output) {
  if (aexcompat::l2_detail::extended_diag_enabled())
    std::cerr << "extended_diag:stream_value plugin_id=" << plugin_id
              << " stream=" << stream << " time=" << (time != nullptr)
              << " output=" << (output != nullptr) << "\n" << std::flush;
  auto* value = legacy_effect_stream(stream);
  // `value` is null for a stale, foreign, disposed, or malformed handle, so
  // nothing may read through it before this refusal. Hoisting the id
  // comparison above this line dereferenced null for exactly the handles the
  // check exists to reject, turning a diagnostic into a crash.
  if (!value || !legacy_effect_stream_parent_live(*value)) return 4;
  // Who may read a stream: the id that opened it, or 0. A negative id is
  // malformed, as at every other entry point here, and a different positive id
  // is a caller naming itself as someone else - the case
  // `verify_aegp_effect_stack` pins by opening under 7 and requiring 8 to be
  // refused.
  //
  // 0 is admitted because it is not a claim to be anyone: an unregistered
  // plug-in has no id of its own, and the open already substituted the host's
  // for it. DeepGlow2 opens its matte stream under one id and reads it under
  // 0, so requiring equality refused the read and ended the frame the stream
  // was opened to answer (issue #958). #909 removed the equality outright for
  // that reason and a later round restored it whole for symmetry with the
  // write side; neither is right, because the write side has an owner to
  // protect and this side has a caller with no id to give. Writes keep the
  // exact match.
  const bool caller_may_read =
      plugin_id == 0 || plugin_id == value->owner_plugin_id;
  if (plugin_id < 0 || !caller_may_read || value->value_live || !time ||
      time->scale == 0 || !output)
    return 4;
  const auto& instance = g_aegp_effect_instances[value->effect_instance_index];
  const auto* parameter = find_effect_parameter(instance, value->param_index);
  if (!parameter) return 4;
  ObjectSnapshot stream_snapshot{};
  if (!scene_registry().snapshot(value->identity, stream_snapshot) ||
      stream_snapshot.stream.value_kind ==
          aexcompat::scene_model::StreamValueKind::no_data)
    return 4;
  std::array<std::byte, 32> result{};
  const std::size_t fixture_slot =
      static_cast<std::size_t>(value->param_index - 1);
  if (value->param_index == 0) {
    std::memcpy(result.data(), &instance.layer, sizeof(instance.layer));
  } else if (instance.loaded_plugin) {
    if (!loaded_effect_stream_value(value->param_index, result)) return 4;
  } else if (!instance.loaded_plugin &&
             fixture_slot < instance.parameter_values.size()) {
    std::memcpy(result.data(),
                instance.parameter_values[fixture_slot].data(),
                sizeof(instance.parameter_values[0]));
  }
  output->stream = stream;
  output->value = result;
  value->value_live = true;
  value->checked_out_value = output;
  if (!scene_registry().create_child(
          ObjectKind::value, value->identity, 0, output,
          u"Stream Value", value->value_identity)) {
    value->value_live = false;
    value->checked_out_value = nullptr;
    return 4;
  }
  ++g_aegp_stream_value_acquires;
  return 0;
}

int32_t __cdecl aegp_dispose_stream_value_v2(AegpStreamValue* output) {
  if (!output) return 4;
  auto* stream = legacy_effect_stream(output->stream);
  Identity value_identity{};
  ObjectSnapshot value_snapshot{};
  if (!stream || !stream->value_live || stream->checked_out_value != output ||
      !scene_registry().identity_for_legacy(
          output, ObjectKind::value, value_identity) ||
      !scene_registry().snapshot(value_identity, value_snapshot) ||
      value_identity != stream->value_identity ||
      value_snapshot.owner != stream->identity ||
      !scene_registry().erase_tree(value_identity))
    return 4;
  output->stream = nullptr;
  stream->value_live = false;
  stream->checked_out_value = nullptr;
  stream->value_identity = {};
  ++g_aegp_stream_value_disposes;
  return 0;
}

int32_t __cdecl aegp_set_stream_value_v2(
    int32_t plugin_id, void* stream, AegpStreamValue* input) {
  aexcompat::scene_transaction::MutationLock mutation_lock;
  auto* value = legacy_effect_stream(stream);
  // A write names its caller. 0 is admitted on the read side because it is not
  // a claim to be anyone, and that is exactly why it is not enough here: the
  // read hands out a value, the write changes one, and a change has to be
  // attributable to the id that owns the stream. So 0 is substituted with the
  // host's id and matched exactly against what the open recorded - which
  // means a caller whose open recorded some other id can read its own stream
  // under 0 and not write to it under 0. Nothing observed needs that write;
  // when something does, it will need an owner, not a wider rule.
  if (!value || !legacy_effect_stream_parent_live(*value) || plugin_id < 0 ||
      (plugin_id == 0 ? kHostPossessionId : plugin_id) != value->owner_plugin_id ||
      !value->value_live || !input ||
      input->stream != stream || value->checked_out_value != input)
    return 4;
  const auto& current = g_aegp_effect_instances[value->effect_instance_index];
  const auto* parameter = find_effect_parameter(current, value->param_index);
  if (!parameter || value->param_index == 0 || !parameter->writable) return 4;
  std::array<double, 4> candidate{};
  std::memcpy(candidate.data(), input->value.data(), sizeof(candidate));
  for (std::size_t index = 0; index < candidate.size(); ++index)
    if (!std::isfinite(candidate[static_cast<std::size_t>(index)])) return 4;
  auto candidate_instances = g_aegp_effect_instances;
  candidate_instances[value->effect_instance_index]
      .parameter_values[static_cast<std::size_t>(value->param_index - 1)] =
          candidate;
  aexcompat::scene_transaction::AtomicSceneTransaction transaction(
      scene_registry(), value->identity.project_id,
      &aexcompat::aegp_external_render_runtime::project_generation,
      std::move(mutation_lock));
  if (!transaction.stage() || !transaction.validate(true)) return 4;
  return transaction.commit(
      [&]() noexcept {
        g_aegp_effect_instances = candidate_instances;
        return true;
      },
      []() noexcept { bump_render_project_timestamp(); }) ? 0 : 4;
}

int32_t __cdecl aegp_dispose_stream_v2(void* stream) {
  auto* value = legacy_effect_stream(stream);
  if (!value || value->value_live ||
      !scene_registry().erase_tree(value->identity))
    return 4;
  value->live = false;
  value->param_index = -1;
  value->effect_instance_index = 0;
  value->effect_instance_generation = 0;
  value->checked_out_value = nullptr;
  value->owner_plugin_id = 0;
  value->identity = {};
  value->value_identity = {};
  value->handle = nullptr;
  ++g_aegp_stream_disposes;
  return 0;
}

int32_t __cdecl aegp_set_dynamic_stream_flag_v2(
    void* stream, uint32_t one_flag, uint8_t undoable, uint8_t set) {
  aexcompat::scene_transaction::MutationLock mutation_lock;
  auto* value = legacy_effect_stream(stream);
  constexpr uint32_t kHidden = 1u << 1;
  if (!value || !legacy_effect_stream_parent_live(*value) ||
      one_flag != kHidden || undoable > 1 || set > 1) return 4;
  const bool hidden = set != 0;
  aexcompat::scene_transaction::AtomicSceneTransaction transaction(
      scene_registry(), value->identity.project_id,
      &aexcompat::aegp_external_render_runtime::project_generation,
      std::move(mutation_lock));
  if (!transaction.stage() || !transaction.validate(true)) return 4;
  return transaction.commit(
      [&]() noexcept {
        value->hidden = hidden;
        const auto& instance =
            g_aegp_effect_instances[value->effect_instance_index];
        if (instance.loaded_plugin && value->param_index > 0) {
          constexpr uint32_t kParamUiInvisible = 1u << 9;
          constexpr std::size_t kParamUiFlagsOffset = 4;
          auto update_ui_flags = [&](std::byte* definition) noexcept {
            uint32_t ui_flags{};
            std::memcpy(&ui_flags, definition + kParamUiFlagsOffset,
                        sizeof(ui_flags));
            if (hidden) ui_flags |= kParamUiInvisible;
            else ui_flags &= ~kParamUiInvisible;
            std::memcpy(definition + kParamUiFlagsOffset, &ui_flags,
                        sizeof(ui_flags));
          };
          auto& param_state = aexcompat::worker_runtime::parameters::state();
          const auto param_index =
              static_cast<std::size_t>(value->param_index);
          if (param_state.ui.active_params &&
              param_index < param_state.ui.active_param_count &&
              param_state.ui.active_params[param_index]) {
            update_ui_flags(static_cast<std::byte*>(
                param_state.ui.active_params[param_index]));
          } else if (param_index - 1 < param_state.records.size()) {
            update_ui_flags(param_state.records[param_index - 1].raw.data());
          }
        }
        return true;
      },
      []() noexcept { bump_render_project_timestamp(); }) ? 0 : 4;
}

int32_t __cdecl aegp_get_effect_param_union_by_index_v3(
    int32_t plugin_id, void* effect, int32_t index, int32_t* type, void* param_union) {
  const auto* instance = resolve_effect_instance(effect, plugin_id);
  if (plugin_id < 0 || !instance || !type || !param_union || index < 0) return 4;
  // The loaded plug-in's own definitions, not the synthetic five below. What
  // this hands back is a PF_ParamDef's union - the definition, not a current
  // value - and `add_param` kept the whole PF_ParamDef the plug-in declared,
  // so the union is the part of it past the header. The type here is the
  // PF one (`AEGP_GetEffectParamUnionByIndex` reports `PF_ParamType`), which
  // is why it is not run through the AEGP translation the stream types use.
  if (instance->loaded_plugin) {
    const auto& records = aexcompat::worker_runtime::parameters::state().records;
    if (static_cast<std::size_t>(index) > records.size()) return 4;
    // Index 0 is the input layer, which has no declaration of its own. The
    // fixture branch below answers it as PF_Param_LAYER with a zeroed union,
    // and the SDK documents the range as `[0, num_param_streams)`, so
    // refusing it here would have failed the documented walk on its first
    // step - which is what the stream path did until it stopped.
    if (index == 0) {
      *type = 0;  // PF_Param_LAYER
      std::memset(param_union, 0, kParamSize - 56);
      ++g_aegp_effect_param_union_calls;
      return 0;
    }
    const auto& record = records[static_cast<std::size_t>(index - 1)];
    static_assert(aexcompat::worker_runtime::parameters::kDefinitionSize ==
                  kParamSize);
    *type = record.type;
    std::memcpy(param_union, record.raw.data() + 56, kParamSize - 56);
    ++g_aegp_effect_param_union_calls;
    return 0;
  }
  if (index >= 5) return 4;
  // AEGP effect inspection is independent of PF selector-local parameter
  // buffers. These are definition unions for the bounded synthetic scene,
  // never current values (which belong to the Stream Suite).
  static constexpr std::array<int32_t, 5> kTypes{0, 1, 4, 5, 10};
  static constexpr std::array<std::array<std::byte, kParamSize - 56>, 5> kUnions{};
  *type = kTypes[static_cast<std::size_t>(index)];
  std::memcpy(param_union, kUnions[static_cast<std::size_t>(index)].data(),
              kUnions[static_cast<std::size_t>(index)].size());
  ++g_aegp_effect_param_union_calls;
  return 0;
}

}  // namespace aexcompat::l2_detail
