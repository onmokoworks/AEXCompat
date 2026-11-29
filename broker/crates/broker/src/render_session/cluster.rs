//! Cluster session opening and synchronous plug-in swaps.

use super::protocol::{FrameWait, PROTOCOL_VERSION, SessionEvent, SessionOpenRequest, invalid};
use super::session::{POST_TERMINATION_COLLECT_TIMEOUT, RenderSession};
use crate::secure_image_dispatch::ApprovedImageArtifact;
use crate::windows_process::WorkerDesktopPolicy;
use serde::Deserialize;
use std::io;
use std::time::Instant;

/// The launch plugin set of a cluster render session (issue #405, design
/// §2): the whole ordered cluster, staged and sealed once, so a
/// `swap_plugin` message only ever selects an index into this
/// launch-authenticated list. `plugins[0]` is the launch plugin and must be
/// the same artifact the base `SessionOpenRequest` names. The shared
/// dependency closure travels in the base request's `dependencies` field;
/// the launch manifest declares both together.
pub struct ClusterRenderPlugins {
    /// The ordered cluster including `plugins[0]`; non-empty, at most 256
    /// (enforced by the manifest validation at launch).
    pub plugins: Vec<ApprovedImageArtifact>,
    /// Parallel to `plugins`: the payload applied when swapping to that
    /// plugin. The entry for `plugins[0]` is ignored — the launch argv
    /// payload wins (design §2.2).
    pub swap_payloads: Vec<Option<String>>,
    /// The declared module bound the session's module audit is validated
    /// against at close (design §5).
    pub module_bound: u32,
}

pub(super) struct ClusterSessionState {
    pub(super) plugin_count: u32,
    pub(super) current_plugin_index: u32,
}

/// The outcome of a `swap_plugin` exchange (design §4.1).
#[derive(Debug)]
pub enum SwapOutcome {
    /// The worker unloaded the previous plugin, loaded the requested one,
    /// and ran GLOBAL_SETUP cleanly; the requested plugin is now current.
    Swapped,
    /// GLOBAL_SETUP returned non-zero for the new plugin: a plugin-local
    /// error, so the session stays usable and whether to continue is the
    /// caller's decision (design §4.1). The requested plugin is loaded and
    /// current; the next frame follows the existing deferred-setup contract.
    PluginError { global_setup_error: i64 },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SwapDone {
    v: u32,
    #[serde(rename = "type")]
    kind: String,
    plugin_index: u32,
    status: String,
    #[serde(default)]
    global_setup_error: Option<i64>,
}

impl RenderSession {
    /// Opens a resident render session over a whole plugin cluster (issue
    /// #405/#816): every plugin is authenticated at its real path, the launch
    /// carries a `cluster-manifest-v2` document, and `swap_plugin` later
    /// selects another manifest member without a new process. The base
    /// request's plugin identity must name `cluster.plugins[0]`.
    pub fn open_cluster(
        request: SessionOpenRequest<'_>,
        cluster: ClusterRenderPlugins,
    ) -> io::Result<RenderSession> {
        Self::open_with_desktop_policy(
            request,
            WorkerDesktopPolicy::Dedicated,
            Some(cluster),
            None,
            None,
            &[],
            None,
            false,
        )
    }

    /// Swaps the loaded plugin to another member of the launch-authenticated
    /// cluster manifest (issue #405, design §4.1): sends
    /// `{"v":1,"type":"swap_plugin","plugin_index":N}` and waits for
    /// `swap_done` under the same three-way wait a frame uses (response pipe,
    /// process-death watcher, deadline). The message carries only an index
    /// into the manifest — never a path or hash — so no launch-time trust
    /// decision is revisited. An out-of-manifest or current index is a plain
    /// caller error rejected before anything is sent; a protocol violation,
    /// worker death, or a missed deadline invalidates the whole session
    /// fail-closed. The broker answers the swap synchronously, so the
    /// "no render_frame until swap_done" contract (design §4.1) holds by
    /// construction.
    pub fn swap_plugin(&mut self, plugin_index: u32) -> io::Result<SwapOutcome> {
        if let Some(invalidation) = &self.invalidation {
            return Err(invalid(format!(
                "render session is invalidated ({}): {}",
                invalidation.reason, invalidation.detail
            )));
        }
        let (plugin_count, current_index) = self
            .cluster
            .as_ref()
            .map(|cluster| (cluster.plugin_count, cluster.current_plugin_index))
            .ok_or_else(|| invalid("render session was not opened as a cluster session"))?;
        if plugin_index >= plugin_count {
            return Err(invalid("swap plugin index is outside the cluster manifest"));
        }
        if plugin_index == current_index {
            return Err(invalid("swap plugin index is the current plugin"));
        }
        // Between exchanges, a queued process-death event fails the swap
        // before anything is sent; a queued message with no exchange in
        // flight is a protocol violation.
        loop {
            match self.receiver.try_recv() {
                Ok(SessionEvent::ProcessExited) => self.process_exit_observed = true,
                Ok(SessionEvent::ReaderViolation) => {
                    return Err(self.invalidate(
                        "response_framing_violation",
                        "the worker broke the response framing before the swap".into(),
                        true,
                        POST_TERMINATION_COLLECT_TIMEOUT,
                    ));
                }
                Ok(SessionEvent::Message(_)) => {
                    return Err(self.invalidate(
                        "unsolicited_response",
                        "a response arrived with no exchange in flight before the swap".into(),
                        true,
                        POST_TERMINATION_COLLECT_TIMEOUT,
                    ));
                }
                Err(_) => break,
            }
        }
        if self.process_exit_observed {
            return Err(self.invalidate(
                "worker_exited",
                "the worker exited before the swap was dispatched".into(),
                true,
                POST_TERMINATION_COLLECT_TIMEOUT,
            ));
        }
        let message =
            format!("{{\"v\":1,\"type\":\"swap_plugin\",\"plugin_index\":{plugin_index}}}");
        if !self.transport.send_message(&message) {
            return Err(self.invalidate(
                "request_pipe_closed",
                "the session request pipe rejected a swap_plugin message".into(),
                true,
                POST_TERMINATION_COLLECT_TIMEOUT,
            ));
        }
        let body = match self.await_frame_response(Instant::now() + self.frame_deadline) {
            FrameWait::Message(body) => body,
            FrameWait::Deadline => {
                return Err(self.invalidate(
                    "swap_deadline",
                    format!(
                        "the swap to plugin {plugin_index} exceeded the {}ms deadline",
                        self.frame_deadline.as_millis()
                    ),
                    true,
                    POST_TERMINATION_COLLECT_TIMEOUT,
                ));
            }
            FrameWait::WorkerGone => {
                return Err(self.invalidate(
                    "worker_exited",
                    format!(
                        "the worker was gone before the swap to plugin {plugin_index} completed"
                    ),
                    true,
                    POST_TERMINATION_COLLECT_TIMEOUT,
                ));
            }
            FrameWait::FramingViolation => {
                return Err(self.invalidate(
                    "response_framing_violation",
                    "the worker broke the response framing during the swap".into(),
                    true,
                    POST_TERMINATION_COLLECT_TIMEOUT,
                ));
            }
        };
        let done: SwapDone = match serde_json::from_slice(&body) {
            Ok(done) => done,
            Err(error) => {
                return Err(self.invalidate(
                    "malformed_swap_done",
                    format!("the swap response did not parse strictly: {error}"),
                    true,
                    POST_TERMINATION_COLLECT_TIMEOUT,
                ));
            }
        };
        if done.v != PROTOCOL_VERSION
            || done.kind != "swap_done"
            || done.plugin_index != plugin_index
        {
            return Err(self.invalidate(
                "swap_done_mismatch",
                format!(
                    "the swap response carried v={} type={} plugin_index={}",
                    done.v, done.kind, done.plugin_index
                ),
                true,
                POST_TERMINATION_COLLECT_TIMEOUT,
            ));
        }
        let outcome = match done.status.as_str() {
            "ok" => {
                if done.global_setup_error.is_some() {
                    return Err(self.invalidate(
                        "malformed_swap_done",
                        "an ok swap response carried a global_setup_error".into(),
                        true,
                        POST_TERMINATION_COLLECT_TIMEOUT,
                    ));
                }
                SwapOutcome::Swapped
            }
            // A GLOBAL_SETUP failure is plugin-local (design §4.1): the
            // session stays usable and the caller decides whether to
            // continue. The worker did swap to the requested plugin, so the
            // broker's current index follows it.
            "error" => match done.global_setup_error {
                Some(global_setup_error) if global_setup_error != 0 => {
                    SwapOutcome::PluginError { global_setup_error }
                }
                _ => {
                    return Err(self.invalidate(
                        "malformed_swap_done",
                        "an error swap response missed a non-zero global_setup_error".into(),
                        true,
                        POST_TERMINATION_COLLECT_TIMEOUT,
                    ));
                }
            },
            other => {
                return Err(self.invalidate(
                    "unknown_swap_status",
                    format!("the swap response reported status {other:?}"),
                    true,
                    POST_TERMINATION_COLLECT_TIMEOUT,
                ));
            }
        };
        self.cluster
            .as_mut()
            .expect("cluster state checked above")
            .current_plugin_index = plugin_index;
        Ok(outcome)
    }
}
