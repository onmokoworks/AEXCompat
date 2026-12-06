// Copyright (c) AEXCompat contributors.
// Internal interface for the AEGP stream, keyframe, and legacy effect-stream
// callbacks extracted from worker_aegp_scene.cpp.

#pragma once

#include <cstddef>
#include <cstdint>

#include "worker_aegp_scene_model.hpp"
#include "worker_aegp_scene_runtime.hpp"
#include "worker_suite_abi.hpp"

enum class AbiPossessionPolicy {
  explicit_plugin_id,
  possessed_borrowed_handle,
};

bool resolve_scene_layer(
    void* handle,
    aexcompat::scene_model::ObjectSnapshot& output,
    uint64_t required_project_id = 0) noexcept;

bool resolve_with_possession_policy(
    void* handle,
    aexcompat::scene_model::ObjectKind kind,
    AbiPossessionPolicy policy,
    int32_t plugin_id,
    aexcompat::scene_model::ObjectSnapshot& output);

bool ensure_effect_identity(std::size_t instance_index);

int32_t __cdecl aegp_get_keyframe_time_v4(
    void* stream, int32_t index, int16_t time_mode,
    aexcompat::suite_abi::AegpTime* time);

namespace aexcompat::l2_detail {

int32_t __cdecl aegp_get_new_effect_stream_by_index_v2(
    int32_t plugin_id, void* effect, int32_t index, void** stream);
int32_t __cdecl aegp_get_loaded_stream_num_keyframes_v4(
    void* stream, int32_t* count);
int32_t __cdecl aegp_get_stream_name_v2(
    void* stream, uint8_t force_english, char* name);
int32_t __cdecl aegp_get_stream_name_v4(
    int32_t plugin_id, void* stream, uint8_t force_english, void** name_handle);
int32_t __cdecl aegp_get_stream_type_v2(void* stream, int32_t* type);
int32_t __cdecl aegp_get_new_stream_value_v2(
    int32_t plugin_id, void* stream, int32_t time_mode,
    const aexcompat::suite_abi::AegpTime* time, uint8_t pre_expression,
    aexcompat::scene_runtime::AegpStreamValue* output);
int32_t __cdecl aegp_dispose_stream_value_v2(
    aexcompat::scene_runtime::AegpStreamValue* output);
int32_t __cdecl aegp_set_stream_value_v2(
    int32_t plugin_id, void* stream,
    aexcompat::scene_runtime::AegpStreamValue* input);
int32_t __cdecl aegp_dispose_stream_v2(void* stream);
int32_t __cdecl aegp_set_dynamic_stream_flag_v2(
    void* stream, uint32_t one_flag, uint8_t undoable, uint8_t set);
int32_t __cdecl aegp_get_effect_param_union_by_index_v3(
    int32_t plugin_id, void* effect, int32_t index, int32_t* type,
    void* param_union);

}  // namespace aexcompat::l2_detail
