//! Resident render session (issue #98 stage 1 PR-C,
//! docs/RENDER_SESSION_PROTOCOL_2026-07-19.md).
//!
//! The broker opens one isolated worker process per session, loads plug-ins
//! in place, keeps the staged worker alive for the session's lifetime, and
//! drives a frame loop over the inherited transport:
//! two anonymous pipes carrying length-prefixed JSON control messages and one
//! anonymous file mapping carrying copy-through pixel slots. The worker never
//! opens a path for session transport (issue #18 lesson).
//!
//! Safety boundaries stay per-frame: every `render_frame` arms a deadline and
//! a dead worker, a stale generation, a mutated header, a checksum mismatch,
//! or an out-of-bounds geometry invalidates the whole session fail-closed.

pub mod actor;
mod audio;
mod batch;
mod cluster;
mod discovery;
mod frame;
mod protocol;
mod session;
mod shared_memory;
mod transport;
mod validation;

pub use batch::run_video_batch;
pub use cluster::{ClusterRenderPlugins, SwapOutcome};
pub use protocol::{
    DiagnosticWorldLayout, EXIT_INVARIANT_FAILURE, EXIT_PROTOCOL_VIOLATION, FrameDepthProvenance,
    FrameOutcome, FramePerformance, FrameReturnMessage, FrameStatus, PluginDataEffectSelector,
    SelectorCrash, SessionInvalidation, SessionLayer, SessionLayerLayout, SessionOpenRequest,
    SessionWorldCapture,
};
pub use session::RenderSession;
pub(crate) use session::settled_as_exited;
// Retain the crate-visible type path even when callers infer the return type.
#[allow(unused_imports)]
pub(crate) use validation::FinalReportValidation;
pub(crate) use validation::{
    CloseReportInvariant, propagate_world_reclamation, validate_close_report,
    validate_final_report, validate_world_teardown,
};
pub use validation::{
    validate_abandoned_smart_heap_corruption_close, validate_abandoned_smart_untouched_close,
    validate_completed_session_close,
};

pub use audio::{AudioRenderSession, AudioSessionOpenRequest, AudioSpanOutcome, AudioSpanStatus};
pub use discovery::{
    CleanupCrashAuthorization, DiscoverySession, InPlaceDiscoverySessionOpenRequest, InspectOutcome,
};

#[cfg(test)]
mod tests;
