#include "worker_mask_keyframe_callbacks.hpp"

#include "worker_aegp_external_render_runtime.hpp"
#include "worker_aegp_scene_model.hpp"
#include "worker_aegp_scene_transaction.hpp"
#include "worker_mask_runtime_internal.hpp"

#include <algorithm>
#include <array>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <iterator>
#include <memory>
#include <utility>

namespace aexcompat::l2_detail {
namespace {

int32_t g_keyframe_apply_failure_after{-1};

bool valid_time(const HostTime* time) { return time && time->scale != 0; }

bool time_less(const HostTime& left, const HostTime& right) {
  return static_cast<int64_t>(left.value) * right.scale <
      static_cast<int64_t>(right.value) * left.scale;
}

aexcompat::scene_model::KeyframeState keyframe_state(
    const HostKeyframe& key) {
  aexcompat::scene_model::KeyframeState state{};
  state.time_value = key.time.value;
  state.time_scale = key.time.scale;
  state.in_interpolation = key.in_interpolation;
  state.out_interpolation = key.out_interpolation;
  state.flags = static_cast<uint32_t>(key.flags);
  state.label = key.label;
  if (!key.spatial_in.vertices.empty()) {
    const auto& vertex = key.spatial_in.vertices.front();
    state.spatial_in = {
        vertex.x, vertex.y, vertex.tangent_in_x, vertex.tangent_in_y};
  }
  if (!key.spatial_out.vertices.empty()) {
    const auto& vertex = key.spatial_out.vertices.front();
    state.spatial_out = {
        vertex.x, vertex.y, vertex.tangent_out_x, vertex.tangent_out_y};
  }
  state.temporal_in[0] = {
      key.temporal_in[0].speed, key.temporal_in[0].influence};
  state.temporal_out[0] = {
      key.temporal_out[0].speed, key.temporal_out[0].influence};
  return state;
}

bool commit_keyframe_candidate(HostStreamRef* stream, HostKeyframe* key,
                               HostKeyframe candidate,
                               aexcompat::scene_transaction::MutationLock&&
                                   mutation_lock) {
  if (!stream || !key) return false;
  aexcompat::scene_model::ObjectSnapshot identity{};
  auto& registry = aexcompat::scene_model::registry();
  if (!registry.snapshot(key->identity, identity)) return false;
  auto staged_identity = identity;
  staged_identity.keyframe = keyframe_state(candidate);
  aexcompat::scene_transaction::AtomicSceneTransaction transaction(
      registry, stream->identity.project_id,
      &aexcompat::aegp_external_render_runtime::project_generation,
      std::move(mutation_lock));
  if (!transaction.stage() || !transaction.validate(true)) return false;
  return transaction.commit(
      [&]() noexcept {
        aexcompat::scene_model::Identity replacement{};
        if (!registry.replace_snapshot(
                identity.identity, staged_identity, replacement))
          return false;
        candidate.identity = replacement;
        *key = std::move(candidate);
        ++g_keyframe_mutations;
        return true;
      },
      []() noexcept { bump_render_project_timestamp(); });
}

bool update_keyframe_local_indices(HostStreamRef* stream) {
  if (!stream || !stream->mask) return false;
  auto& registry = aexcompat::scene_model::registry();
  int32_t index = 0;
  for (const auto& keyframe : stream->mask->keyframes) {
    const auto identity = keyframe.identity;
    if (identity != aexcompat::scene_model::Identity{} &&
        !registry.update_local_index(identity, index))
      return false;
    ++index;
  }
  return true;
}

bool register_keyframe_stream_values_atomic(
    HostStreamRef* stream, HostKeyframe* key,
    StreamValue* in_value, StreamValue* out_value) {
  std::array<StreamValue*, 2> values{};
  std::array<const OutlineData*, 2> sources{};
  std::size_t requested = 0;
  if (in_value) {
    values[requested] = in_value;
    sources[requested++] = &key->spatial_in;
  }
  if (out_value) {
    values[requested] = out_value;
    sources[requested++] = &key->spatial_out;
  }

  auto& registry = aexcompat::scene_model::registry();
  if (requested == 0 ||
      !registry.can_create_children(key->identity, requested))
    return false;

  std::size_t reserved_values = 0;
  try {
    g_stream_values.reserve(g_stream_values.size() + requested);
    for (; reserved_values < requested; ++reserved_values) {
      auto owned = std::make_unique<OutlineData>(*sources[reserved_values]);
      OutlineData* outline = owned.get();
      const auto inserted = g_stream_values.emplace(
          values[reserved_values],
          CheckedStreamValue{
              stream, outline, key, std::move(owned), {}});
      if (!inserted.second) break;
    }
  } catch (...) {
  }
  if (reserved_values != requested) {
    for (std::size_t index = 0; index < reserved_values; ++index)
      g_stream_values.erase(values[index]);
    return false;
  }

  std::array<aexcompat::scene_model::Identity, 2> identities{};
  const bool registered = requested == 2
      ? registry.create_child_pair(
            aexcompat::scene_model::ObjectKind::value, key->identity,
            {0, 1}, {values[0], values[1]},
            u"Keyframe Tangent", identities)
      : registry.create_child(
            aexcompat::scene_model::ObjectKind::value, key->identity,
            0, values[0], u"Keyframe Tangent", identities[0]);
  if (!registered) {
    for (std::size_t index = 0; index < requested; ++index)
      g_stream_values.erase(values[index]);
    return false;
  }

  for (std::size_t index = 0; index < requested; ++index) {
    auto& checked = g_stream_values.find(values[index])->second;
    checked.identity = identities[index];
    values[index]->stream = stream->handle;
    values[index]->value = &checked.outline->outline;
  }
  stream->live_values += static_cast<uint32_t>(requested);
  stream->mask->value_live = true;
  g_mask_lifetime.values_acquired += static_cast<uint32_t>(requested);
  return true;
}

bool usable_keyframe_stream(const HostStreamRef* stream) {
  return stream && stream->kind == DynamicNodeKind::MaskOutline &&
      stream->mask && usable_mask(stream->mask);
}

}  // namespace

bool time_equal(const HostTime& left, const HostTime& right) {
  return static_cast<int64_t>(left.value) * right.scale ==
      static_cast<int64_t>(right.value) * left.scale;
}

OutlineData* sampled_outline(HostStreamRef* stream, const HostTime* time,
                             std::unique_ptr<OutlineData>& owned) {
  if (!stream) return nullptr;
  auto& keys = stream->mask->keyframes;
  const auto snapshot = [&owned](const OutlineData& source) {
    owned = std::make_unique<OutlineData>(source);
    return owned.get();
  };
  if (keys.empty() || !time) return snapshot(*stream->mask);
  if (!valid_time(time)) return nullptr;
  auto upper = std::find_if(keys.begin(), keys.end(),
      [time](const auto& key) { return time_less(*time, key.time); });
  if (upper == keys.begin()) return snapshot(*upper);
  if (upper == keys.end()) return snapshot(keys.back());
  auto lower = std::prev(upper);
  if (time_equal(lower->time, *time) || lower->out_interpolation == 3)
    return snapshot(*lower);
  if (lower->open != upper->open || lower->vertices.size() != upper->vertices.size() ||
      lower->feathers.size() != upper->feathers.size()) return snapshot(*lower);
  const double lower_seconds = static_cast<double>(lower->time.value) / lower->time.scale;
  const double upper_seconds = static_cast<double>(upper->time.value) / upper->time.scale;
  const double requested_seconds = static_cast<double>(time->value) / time->scale;
  if (!(upper_seconds > lower_seconds)) return snapshot(*lower);
  const double amount = (requested_seconds - lower_seconds) / (upper_seconds - lower_seconds);
  owned = std::make_unique<OutlineData>(static_cast<const OutlineData&>(*lower));
  const auto blend = [amount](double left, double right) { return left + (right - left) * amount; };
  for (std::size_t index = 0; index < owned->vertices.size(); ++index) {
    const MaskVertex& left = lower->vertices[index]; const MaskVertex& right = upper->vertices[index];
    owned->vertices[index] = {blend(left.x, right.x), blend(left.y, right.y),
        blend(left.tangent_in_x, right.tangent_in_x),
        blend(left.tangent_in_y, right.tangent_in_y),
        blend(left.tangent_out_x, right.tangent_out_x),
        blend(left.tangent_out_y, right.tangent_out_y)};
  }
  for (std::size_t index = 0; index < owned->feathers.size(); ++index) {
    const MaskFeather& left = lower->feathers[index]; const MaskFeather& right = upper->feathers[index];
    if (left.segment != right.segment || left.interp != right.interp || left.type != right.type)
      return snapshot(*lower);
    owned->feathers[index].segment_s = blend(left.segment_s, right.segment_s);
    owned->feathers[index].radius = blend(left.radius, right.radius);
    owned->feathers[index].ui_corner_angle = static_cast<float>(
        blend(left.ui_corner_angle, right.ui_corner_angle));
    owned->feathers[index].tension = static_cast<float>(blend(left.tension, right.tension));
  }
  return owned.get();
}

HostKeyframe* keyframe_at(HostStreamRef* stream, int32_t index) {
  if (!stream || stream->kind != DynamicNodeKind::MaskOutline || index < 0 ||
      static_cast<std::size_t>(index) >= stream->mask->keyframes.size())
    return nullptr;
  auto item = stream->mask->keyframes.begin();
  std::advance(item, index);
  return &*item;
}

bool ensure_keyframe_identity(HostStreamRef* stream, HostKeyframe* key,
                              int32_t index) {
  if (!stream || !key || index < 0) return false;
  aexcompat::scene_model::ObjectSnapshot snapshot{};
  auto& registry = aexcompat::scene_model::registry();
  if (key->identity != aexcompat::scene_model::Identity{} &&
      registry.snapshot(key->identity, snapshot))
    return snapshot.owner == stream->identity;
  if (!registry.create_child(
          aexcompat::scene_model::ObjectKind::keyframe,
          stream->identity, index, key, u"Mask Keyframe",
          key->identity))
    return false;
  return registry.initialize_keyframe_state(
      key->identity, keyframe_state(*key));
}

AddKeyframesTransaction* find_add_transaction(void* handle) {
  const auto found = std::find_if(g_add_keyframe_transactions.begin(),
      g_add_keyframe_transactions.end(), [handle](auto& item) { return handle == &item.opaque; });
  return found == g_add_keyframe_transactions.end() ? nullptr : &*found;
}

HostKeyframe snapshot_keyframe(const HostMask& mask, const HostTime& time) {
  HostKeyframe key;
  static_cast<OutlineData&>(key) = static_cast<const OutlineData&>(mask);
  key.spatial_in = static_cast<const OutlineData&>(mask);
  key.spatial_out = static_cast<const OutlineData&>(mask);
  key.time = time;
  return key;
}

int32_t __cdecl get_stream_num_keyframes(void* stream, int32_t* count) {
  HostStreamRef* record = find_stream(stream);
  if (!record || !count) return 4;
  if (record->kind == DynamicNodeKind::MaskOutline) {
    int32_t index = 0;
    for (auto& key : record->mask->keyframes)
      if (!ensure_keyframe_identity(record, &key, index++)) return 4;
  }
  *count = record->kind == DynamicNodeKind::MaskOutline
      ? static_cast<int32_t>(record->mask->keyframes.size()) : 0;
  return 0;
}

int32_t __cdecl get_keyframe_time(void* stream, int32_t index, int16_t time_mode,
                                  HostTime* time) {
  HostKeyframe* key = keyframe_at(find_stream(stream), index);
  HostStreamRef* record = find_stream(stream);
  key = keyframe_at(record, index);
  if (!key || !ensure_keyframe_identity(record, key, index) ||
      !time || time_mode < 0 || time_mode > 1)
    return 4;
  *time = key->time;
  return 0;
}

int32_t __cdecl insert_keyframe(void* stream, int16_t time_mode, const HostTime* time,
                                int32_t* index) {
  HostStreamRef* record = find_stream(stream);
  if (!record || time_mode < 0 || time_mode > 1 || !valid_time(time) ||
      !index) {
    ++g_invalid_keyframe_operations; return 4;
  }
  aexcompat::scene_transaction::MutationLock mutation_lock;
  if (record->mask->keyframes.size() >= kMaxKeyframesPerStream) {
    ++g_invalid_keyframe_operations; return 4;
  }
  auto position = record->mask->keyframes.begin();
  int32_t found_index = 0;
  while (position != record->mask->keyframes.end() && time_less(position->time, *time)) {
    ++position; ++found_index;
  }
  if (position != record->mask->keyframes.end() && time_equal(position->time, *time)) {
    *index = found_index; return 0;
  }
  HostKeyframe candidate = snapshot_keyframe(*record->mask, *time);
  auto& registry = aexcompat::scene_model::registry();
  if (!registry.can_create_child(record->identity)) {
    ++g_invalid_keyframe_operations;
    return 4;
  }
  aexcompat::scene_model::Registry::MutationCheckpoint
      registry_checkpoint{};
  if (!registry.capture_mutation_checkpoint(registry_checkpoint)) {
    ++g_invalid_keyframe_operations;
    return 4;
  }
  auto keyframes_before_apply = record->mask->keyframes;
  const uint32_t mutations_before_apply = g_keyframe_mutations;
  aexcompat::scene_transaction::AtomicSceneTransaction transaction(
      registry, record->identity.project_id,
      &aexcompat::aegp_external_render_runtime::project_generation,
      std::move(mutation_lock));
  if (!transaction.stage() || !transaction.validate(true)) return 4;
  const bool committed = transaction.commit(
      [&]() noexcept {
        if (!registry.create_child(
                aexcompat::scene_model::ObjectKind::keyframe,
                record->identity, found_index, nullptr, u"Mask Keyframe",
                candidate.identity) ||
            !registry.initialize_keyframe_state(
                candidate.identity, keyframe_state(candidate)))
          return false;
        record->mask->keyframes.insert(position, std::move(candidate));
        if (!update_keyframe_local_indices(record)) return false;
        ++g_keyframe_mutations;
        *index = found_index;
        return true;
      },
      [&]() noexcept {
        record->mask->keyframes.swap(keyframes_before_apply);
        g_keyframe_mutations = mutations_before_apply;
        return registry.restore_mutation_checkpoint(registry_checkpoint);
      },
      []() noexcept { bump_render_project_timestamp(); });
  return committed ? 0 : 4;
}

void inject_keyframe_apply_failure_after(int32_t applied_count) noexcept {
  g_keyframe_apply_failure_after = applied_count > 0 ? applied_count : -1;
}

int32_t __cdecl delete_keyframe(void* stream, int32_t index) {
  HostStreamRef* record = find_stream(stream);
  if (!record) {
    ++g_invalid_keyframe_operations; return 4;
  }
  aexcompat::scene_transaction::MutationLock mutation_lock;
  HostKeyframe* key = keyframe_at(record, index);
  if (!key || !ensure_keyframe_identity(record, key, index) ||
      std::any_of(g_stream_values.begin(), g_stream_values.end(),
      [key](const auto& item) { return item.second.source_keyframe == key; })) {
    ++g_invalid_keyframe_operations; return 4;
  }
  auto position = record->mask->keyframes.begin(); std::advance(position, index);
  const auto identity = key->identity;
  auto& registry = aexcompat::scene_model::registry();
  aexcompat::scene_model::Registry::MutationCheckpoint
      registry_checkpoint{};
  if (!registry.capture_mutation_checkpoint(registry_checkpoint)) {
    ++g_invalid_keyframe_operations;
    return 4;
  }
  auto keyframes_before_apply = record->mask->keyframes;
  const uint32_t mutations_before_apply = g_keyframe_mutations;
  aexcompat::scene_transaction::AtomicSceneTransaction transaction(
      registry, record->identity.project_id,
      &aexcompat::aegp_external_render_runtime::project_generation,
      std::move(mutation_lock));
  if (!transaction.stage() || !transaction.validate(true)) return 4;
  return transaction.commit(
      [&]() noexcept {
        if (!registry.erase_tree(identity)) return false;
        record->mask->keyframes.erase(position);
        if (!update_keyframe_local_indices(record)) return false;
        ++g_keyframe_mutations;
        return true;
      },
      [&]() noexcept {
        record->mask->keyframes.swap(keyframes_before_apply);
        g_keyframe_mutations = mutations_before_apply;
        return registry.restore_mutation_checkpoint(registry_checkpoint);
      },
      []() noexcept { bump_render_project_timestamp(); }) ? 0 : 4;
}

int32_t __cdecl get_new_keyframe_value(int32_t plugin_id, void* stream, int32_t index,
                                       StreamValue* value) {
  HostStreamRef* record = find_stream(stream);
  HostKeyframe* key = keyframe_at(record, index);
  if (plugin_id != 1 || !record || !key ||
      !ensure_keyframe_identity(record, key, index) || !value ||
      g_stream_values.size() >= kMaxCheckedStreamValues ||
      g_stream_values.find(value) != g_stream_values.end()) {
    ++g_invalid_keyframe_operations; return 4;
  }
  auto owned = std::make_unique<OutlineData>(static_cast<const OutlineData&>(*key));
  OutlineData* outline = owned.get();
  aexcompat::scene_model::Identity value_identity{};
  if (!aexcompat::scene_model::registry().create_child(
          aexcompat::scene_model::ObjectKind::value, key->identity,
          0, value, u"Keyframe Value", value_identity)) {
    ++g_invalid_keyframe_operations;
    return 4;
  }
  ++record->live_values; record->mask->value_live = true;
  g_stream_values.emplace(value, CheckedStreamValue{
      record, outline, key, std::move(owned), value_identity});
  ++g_mask_lifetime.values_acquired;
  value->stream = record->handle; value->value = &outline->outline;
  return 0;
}

int32_t __cdecl set_keyframe_value(void* stream, int32_t index, const StreamValue* value) {
  HostStreamRef* record = find_stream(stream);
  OutlineData* source = value ? find_outline(value->value) : nullptr;
  if (!record || !source) {
    ++g_invalid_keyframe_operations;
    return 4;
  }
  aexcompat::scene_transaction::MutationLock mutation_lock;
  HostKeyframe* key = keyframe_at(record, index);
  if (!key || !ensure_keyframe_identity(record, key, index) ||
      source == key) {
    ++g_invalid_keyframe_operations;
    return 4;
  }
  HostKeyframe candidate = *key;
  static_cast<OutlineData&>(candidate) = *source;
  return commit_keyframe_candidate(
             record, key, std::move(candidate), std::move(mutation_lock))
      ? 0 : 4;
}

int32_t __cdecl get_stream_value_dimensionality(void* stream, int16_t* dimensions) {
  if (!find_stream(stream) || !dimensions) return 4;
  *dimensions = 0; return 0;
}

int32_t __cdecl get_stream_temporal_dimensionality(void* stream, int16_t* dimensions) {
  if (!find_stream(stream) || !dimensions) return 4;
  *dimensions = kHostTemporalDimensions; return 0;
}

int32_t __cdecl get_new_keyframe_spatial_tangents(int32_t plugin_id, void* stream,
                                                   int32_t index, StreamValue* in_value,
                                                   StreamValue* out_value) {
  HostStreamRef* record = find_stream(stream);
  HostKeyframe* key = keyframe_at(record, index);
  const std::size_t requested = (in_value ? 1u : 0u) + (out_value ? 1u : 0u);
  if (plugin_id != 1 || !record || !key ||
      requested == 0 || in_value == out_value ||
      g_stream_values.size() + requested > kMaxCheckedStreamValues ||
      (in_value && g_stream_values.find(in_value) != g_stream_values.end()) ||
      (out_value && g_stream_values.find(out_value) != g_stream_values.end())) {
    ++g_invalid_keyframe_operations; return 4;
  }
  auto& registry = aexcompat::scene_model::registry();
  aexcompat::scene_model::ObjectSnapshot registered_key{};
  if ((!registry.snapshot(key->identity, registered_key) &&
       !registry.can_create_children(
           record->identity, requested + 1)) ||
      !ensure_keyframe_identity(record, key, index)) {
    ++g_invalid_keyframe_operations;
    return 4;
  }
  if (!register_keyframe_stream_values_atomic(
          record, key, in_value, out_value)) {
    ++g_invalid_keyframe_operations;
    return 4;
  }
  return 0;
}

int32_t __cdecl set_keyframe_spatial_tangents(void* stream, int32_t index,
                                               const StreamValue* in_value,
                                               const StreamValue* out_value) {
  HostStreamRef* record = find_stream(stream);
  const auto checked_for_stream = [record](const StreamValue* value) -> OutlineData* {
    if (!value) return nullptr;
    const auto found = g_stream_values.find(const_cast<StreamValue*>(value));
    return found != g_stream_values.end() && found->second.stream == record &&
        value->stream == record->handle && found->second.outline &&
        value->value == &found->second.outline->outline
        ? found->second.outline : nullptr;
  };
  OutlineData* in_outline = checked_for_stream(in_value);
  OutlineData* out_outline = checked_for_stream(out_value);
  if (!record || (!in_value && !out_value) || (in_value && !in_outline) ||
      (out_value && !out_outline)) {
    ++g_invalid_keyframe_operations; return 4;
  }
  aexcompat::scene_transaction::MutationLock mutation_lock;
  HostKeyframe* key = keyframe_at(record, index);
  if (!key || !ensure_keyframe_identity(record, key, index)) {
    ++g_invalid_keyframe_operations; return 4;
  }
  HostKeyframe candidate = *key;
  if (in_outline) candidate.spatial_in = *in_outline;
  if (out_outline) candidate.spatial_out = *out_outline;
  return commit_keyframe_candidate(
             record, key, std::move(candidate), std::move(mutation_lock))
      ? 0 : 4;
}

int32_t __cdecl get_keyframe_temporal_ease(void* stream, int32_t index, int32_t dimension,
                                            KeyframeEase* in_ease,
                                            KeyframeEase* out_ease) {
  HostStreamRef* record = find_stream(stream);
  HostKeyframe* key = keyframe_at(record, index);
  if (!key || !ensure_keyframe_identity(record, key, index) ||
      dimension < 0 || dimension >= kHostTemporalDimensions ||
      (!in_ease && !out_ease)) {
    ++g_invalid_keyframe_operations; return 4;
  }
  if (in_ease) *in_ease = key->temporal_in[dimension];
  if (out_ease) *out_ease = key->temporal_out[dimension];
  return 0;
}

int32_t __cdecl set_keyframe_temporal_ease(void* stream, int32_t index, int32_t dimension,
                                            const KeyframeEase* in_ease,
                                            const KeyframeEase* out_ease) {
  HostStreamRef* record = find_stream(stream);
  const auto valid_ease = [](const KeyframeEase* ease) {
    return !ease || (std::isfinite(ease->speed) &&
        std::isfinite(ease->influence) && ease->influence >= 0.0 &&
        ease->influence <= 100.0);
  };
  if (!record || dimension < 0 || dimension >= kHostTemporalDimensions ||
      (!in_ease && !out_ease) || !valid_ease(in_ease) ||
      !valid_ease(out_ease)) {
    ++g_invalid_keyframe_operations; return 4;
  }
  aexcompat::scene_transaction::MutationLock mutation_lock;
  HostKeyframe* key = keyframe_at(record, index);
  if (!key || !ensure_keyframe_identity(record, key, index)) {
    ++g_invalid_keyframe_operations; return 4;
  }
  HostKeyframe candidate = *key;
  if (in_ease) candidate.temporal_in[dimension] = *in_ease;
  if (out_ease) candidate.temporal_out[dimension] = *out_ease;
  return commit_keyframe_candidate(
             record, key, std::move(candidate), std::move(mutation_lock))
      ? 0 : 4;
}

int32_t __cdecl get_keyframe_flags(void* stream, int32_t index, int32_t* flags) {
  HostStreamRef* record = find_stream(stream);
  HostKeyframe* key = keyframe_at(record, index);
  if (!key || !ensure_keyframe_identity(record, key, index) || !flags)
    return 4;
  *flags = key->flags; return 0;
}

int32_t __cdecl set_keyframe_flag(void* stream, int32_t index, int32_t flag, uint8_t enabled) {
  HostStreamRef* record = find_stream(stream);
  if (!record || flag == 0 || (flag & ~0x1f) != 0 ||
      (flag & (flag - 1)) != 0 || enabled > 1) {
    ++g_invalid_keyframe_operations; return 4;
  }
  aexcompat::scene_transaction::MutationLock mutation_lock;
  HostKeyframe* key = keyframe_at(record, index);
  if (!key || !ensure_keyframe_identity(record, key, index)) {
    ++g_invalid_keyframe_operations; return 4;
  }
  HostKeyframe candidate = *key;
  if (enabled) candidate.flags |= flag;
  else candidate.flags &= ~flag;
  return commit_keyframe_candidate(
             record, key, std::move(candidate), std::move(mutation_lock))
      ? 0 : 4;
}

int32_t __cdecl get_keyframe_interpolation(void* stream, int32_t index,
                                           int32_t* in_interp, int32_t* out_interp) {
  HostStreamRef* record = find_stream(stream);
  HostKeyframe* key = keyframe_at(record, index);
  if (!key || !ensure_keyframe_identity(record, key, index) ||
      (!in_interp && !out_interp))
    return 4;
  if (in_interp) *in_interp = key->in_interpolation;
  if (out_interp) *out_interp = key->out_interpolation;
  return 0;
}

int32_t __cdecl set_keyframe_interpolation(void* stream, int32_t index,
                                           int32_t in_interp, int32_t out_interp) {
  HostStreamRef* record = find_stream(stream);
  if (!record || in_interp < 0 || in_interp > 3 ||
      out_interp < 0 || out_interp > 3) {
    ++g_invalid_keyframe_operations; return 4;
  }
  aexcompat::scene_transaction::MutationLock mutation_lock;
  HostKeyframe* key = keyframe_at(record, index);
  if (!key || !ensure_keyframe_identity(record, key, index)) {
    ++g_invalid_keyframe_operations; return 4;
  }
  HostKeyframe candidate = *key;
  candidate.in_interpolation = in_interp;
  candidate.out_interpolation = out_interp;
  return commit_keyframe_candidate(
             record, key, std::move(candidate), std::move(mutation_lock))
      ? 0 : 4;
}

int32_t __cdecl start_add_keyframes(void* stream, void** transaction) {
  HostStreamRef* record = find_stream(stream);
  if (!usable_keyframe_stream(record) || !transaction ||
      g_add_keyframe_transactions.size() >= 8) {
    ++g_invalid_keyframe_operations; return 4;
  }
  g_add_keyframe_transactions.push_back({{}, record, {}});
  *transaction = &g_add_keyframe_transactions.back().opaque;
  return 0;
}

int32_t __cdecl add_keyframes(void* handle, int16_t time_mode, const HostTime* time,
                              int32_t* index) {
  AddKeyframesTransaction* transaction = find_add_transaction(handle);
  if (!transaction || !usable_keyframe_stream(transaction->stream) ||
      time_mode < 0 || time_mode > 1 || !valid_time(time) || !index ||
      transaction->stream->mask->keyframes.size() + transaction->staged.size() >=
          kMaxKeyframesPerStream) {
    ++g_invalid_keyframe_operations; return 4;
  }
  const auto duplicate = std::find_if(transaction->staged.begin(), transaction->staged.end(),
      [time](const auto& key) { return time_equal(key.time, *time); });
  if (duplicate != transaction->staged.end()) {
    *index = static_cast<int32_t>(duplicate - transaction->staged.begin()); return 0;
  }
  transaction->staged.push_back(snapshot_keyframe(*transaction->stream->mask, *time));
  *index = static_cast<int32_t>(transaction->staged.size() - 1);
  return 0;
}

int32_t __cdecl set_add_keyframe(void* handle, int32_t index, const StreamValue* value) {
  AddKeyframesTransaction* transaction = find_add_transaction(handle);
  OutlineData* source = value ? find_outline(value->value) : nullptr;
  if (!transaction || !usable_keyframe_stream(transaction->stream) ||
      index < 0 ||
      static_cast<std::size_t>(index) >= transaction->staged.size() ||
      !source) { ++g_invalid_keyframe_operations; return 4; }
  static_cast<OutlineData&>(transaction->staged[index]) = *source;
  return 0;
}

int32_t __cdecl end_add_keyframes(uint8_t add, void* handle) {
  AddKeyframesTransaction* transaction = find_add_transaction(handle);
  if (!transaction) { ++g_invalid_keyframe_operations; return 4; }
  struct CleanupGuard {
    AddKeyframesTransaction* transaction;
    ~CleanupGuard() {
      const auto found = std::find_if(
          g_add_keyframe_transactions.begin(),
          g_add_keyframe_transactions.end(),
          [this](auto& item) { return &item == transaction; });
      if (found != g_add_keyframe_transactions.end())
        g_add_keyframe_transactions.erase(found);
    }
  } cleanup{transaction};
  if (add > 1) {
    ++g_invalid_keyframe_operations;
    return 4;
  }
  auto* stream = transaction->stream;
  if (!usable_keyframe_stream(stream)) {
    ++g_invalid_keyframe_operations;
    return 4;
  }
  auto staged = transaction->staged;
  auto& registry = aexcompat::scene_model::registry();
  aexcompat::scene_transaction::AtomicSceneTransaction atomic(
      registry, stream->identity.project_id,
      &aexcompat::aegp_external_render_runtime::project_generation);
  if (!atomic.stage()) return 4;
  if (!add) {
    atomic.cancel();
  } else {
    std::size_t new_count = 0;
    for (const auto& candidate : staged) {
      const auto duplicate = std::find_if(
          stream->mask->keyframes.begin(),
          stream->mask->keyframes.end(),
          [&](const auto& key) {
            return time_equal(key.time, candidate.time);
          });
      if (duplicate == stream->mask->keyframes.end()) ++new_count;
    }
    if (!atomic.validate(
            new_count == 0 ||
            registry.can_create_children(
                stream->identity, new_count))) {
      ++g_invalid_keyframe_operations;
      return 4;
    }
    aexcompat::scene_model::Registry::MutationCheckpoint
        registry_checkpoint{};
    if (!registry.capture_mutation_checkpoint(registry_checkpoint)) {
      ++g_invalid_keyframe_operations;
      return 4;
    }
    auto keyframes_before_apply = stream->mask->keyframes;
    const uint32_t mutations_before_apply = g_keyframe_mutations;
    std::size_t applied_count = 0;
    if (!atomic.commit(
            [&]() noexcept {
              for (auto& candidate : staged) {
                auto position = stream->mask->keyframes.begin();
                int32_t key_index = 0;
                while (position != stream->mask->keyframes.end() &&
                       time_less(position->time, candidate.time)) {
                  ++position;
                  ++key_index;
                }
                if (position != stream->mask->keyframes.end() &&
                    time_equal(position->time, candidate.time))
                  continue;
                if (!registry.create_child(
                        aexcompat::scene_model::ObjectKind::keyframe,
                        stream->identity, key_index, nullptr,
                        u"Mask Keyframe", candidate.identity) ||
                    !registry.initialize_keyframe_state(
                        candidate.identity,
                        keyframe_state(candidate)))
                  return false;
                stream->mask->keyframes.insert(
                    position, std::move(candidate));
                ++g_keyframe_mutations;
                ++applied_count;
                if (g_keyframe_apply_failure_after > 0 &&
                    applied_count >= static_cast<std::size_t>(
                        g_keyframe_apply_failure_after)) {
                  g_keyframe_apply_failure_after = -1;
                  return false;
                }
              }
              return update_keyframe_local_indices(stream);
            },
            [&]() noexcept {
              stream->mask->keyframes.swap(keyframes_before_apply);
              g_keyframe_mutations = mutations_before_apply;
              return registry.restore_mutation_checkpoint(
                  registry_checkpoint);
            },
            []() noexcept { bump_render_project_timestamp(); })) {
      ++g_invalid_keyframe_operations;
      return 4;
    }
  }
  return 0;
}

int32_t __cdecl get_keyframe_label(void* stream, int32_t index, int32_t* label) {
  HostStreamRef* record = find_stream(stream);
  HostKeyframe* key = keyframe_at(record, index);
  if (!key || !ensure_keyframe_identity(record, key, index) || !label)
    return 4;
  *label = key->label; return 0;
}

int32_t __cdecl set_keyframe_label(void* stream, int32_t index, int32_t label) {
  HostStreamRef* record = find_stream(stream);
  if (!record || label < 0 || label > 16) {
    ++g_invalid_keyframe_operations;
    return 4;
  }
  aexcompat::scene_transaction::MutationLock mutation_lock;
  HostKeyframe* key = keyframe_at(record, index);
  if (!key || !ensure_keyframe_identity(record, key, index)) {
    ++g_invalid_keyframe_operations;
    return 4;
  }
  HostKeyframe candidate = *key;
  candidate.label = label;
  return commit_keyframe_candidate(
             record, key, std::move(candidate), std::move(mutation_lock))
      ? 0 : 4;
}

}  // namespace aexcompat::l2_detail
