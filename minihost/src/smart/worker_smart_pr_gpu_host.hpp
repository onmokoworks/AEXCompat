#pragma once

#include "worker_smart_dispatch.hpp"
#include "worker_smart_video_frames.hpp"

namespace aexcompat::worker_runtime::smart_dispatch::pr_host {

/// Self-test contract: Premiere GPU suites reject any FrameRecord whose scalar
/// dimensions diverge from its underlying VideoFrame world extent.
bool verify_frame_extent_suite_contract();

/// Drive one Premiere GPU-filter render. Returns true only when it produced a
/// valid output frame into the guarded buffer; any failure returns false so the
/// caller falls through to the ordinary PF SmartFX path.
bool run_pr_gpu_filter(const Request& request, VideoFrameCpuWorlds& frames,
                       smart_execution::Result& result);

}  // namespace aexcompat::worker_runtime::smart_dispatch::pr_host
