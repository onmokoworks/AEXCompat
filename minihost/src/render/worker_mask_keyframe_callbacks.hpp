#pragma once

#include <cstdint>
#include <memory>

namespace aexcompat::l2_detail {

struct AddKeyframesTransaction;
struct HostKeyframe;
struct HostMask;
struct HostStreamRef;
struct HostTime;
struct KeyframeEase;
struct OutlineData;
struct StreamValue;

bool time_equal(const HostTime&, const HostTime&);
HostKeyframe snapshot_keyframe(const HostMask&, const HostTime&);
OutlineData* sampled_outline(HostStreamRef*, const HostTime*,
                             std::unique_ptr<OutlineData>&);
HostKeyframe* keyframe_at(HostStreamRef*, int32_t);
bool ensure_keyframe_identity(HostStreamRef*, HostKeyframe*, int32_t);
AddKeyframesTransaction* find_add_transaction(void*);
void inject_keyframe_apply_failure_after(int32_t applied_count) noexcept;

int32_t __cdecl get_stream_num_keyframes(void*, int32_t*);
int32_t __cdecl get_keyframe_time(void*, int32_t, int16_t, HostTime*);
int32_t __cdecl insert_keyframe(void*, int16_t, const HostTime*, int32_t*);
int32_t __cdecl delete_keyframe(void*, int32_t);
int32_t __cdecl get_new_keyframe_value(int32_t, void*, int32_t, StreamValue*);
int32_t __cdecl set_keyframe_value(void*, int32_t, const StreamValue*);
int32_t __cdecl get_stream_value_dimensionality(void*, int16_t*);
int32_t __cdecl get_stream_temporal_dimensionality(void*, int16_t*);
int32_t __cdecl get_new_keyframe_spatial_tangents(int32_t, void*, int32_t,
                                                  StreamValue*, StreamValue*);
int32_t __cdecl set_keyframe_spatial_tangents(void*, int32_t,
                                              const StreamValue*,
                                              const StreamValue*);
int32_t __cdecl get_keyframe_temporal_ease(void*, int32_t, int32_t,
                                           KeyframeEase*, KeyframeEase*);
int32_t __cdecl set_keyframe_temporal_ease(void*, int32_t, int32_t,
                                           const KeyframeEase*,
                                           const KeyframeEase*);
int32_t __cdecl get_keyframe_flags(void*, int32_t, int32_t*);
int32_t __cdecl set_keyframe_flag(void*, int32_t, int32_t, uint8_t);
int32_t __cdecl get_keyframe_interpolation(void*, int32_t, int32_t*, int32_t*);
int32_t __cdecl set_keyframe_interpolation(void*, int32_t, int32_t, int32_t);
int32_t __cdecl start_add_keyframes(void*, void**);
int32_t __cdecl add_keyframes(void*, int16_t, const HostTime*, int32_t*);
int32_t __cdecl set_add_keyframe(void*, int32_t, const StreamValue*);
int32_t __cdecl end_add_keyframes(uint8_t, void*);
int32_t __cdecl get_keyframe_label(void*, int32_t, int32_t*);
int32_t __cdecl set_keyframe_label(void*, int32_t, int32_t);

}  // namespace aexcompat::l2_detail
