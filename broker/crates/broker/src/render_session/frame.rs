//! Per-frame dispatch, deadlines, dynamic attributes, and telemetry.

use super::protocol::{
    FrameDone, FrameOutcome, FramePerformance, FrameStatus, FrameWait, MAX_MESSAGE_BYTES,
    PROTOCOL_VERSION, SessionEvent, invalid,
};
use super::session::{CLOSE_COLLECT_TIMEOUT, POST_TERMINATION_COLLECT_TIMEOUT, RenderSession};
use super::shared_memory::{INPUT_GENERATION_OFFSET, OUTPUT_GENERATION_OFFSET};
use super::validation::{
    MAX_RESIZE_DIMENSION, MAX_RESIZE_PIXELS, SELECTOR_FAULT_SUBSTITUTE, admissible_return_message,
    admissible_selector_name, is_fatal_session_error, valid_dependency_basename,
};
use crate::image_render::{InteractiveParameter, RenderUiAction, encode_interactive_payload};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io;
use std::time::Instant;

impl RenderSession {
    fn observe_frame_memory(&mut self, current_time: i32, outcome: FrameOutcome) -> FrameOutcome {
        let (width, height) = match &outcome.status {
            FrameStatus::Rendered { width, height, .. } => (*width, *height),
            _ => (self.geometry.width, self.geometry.height),
        };
        let performance = &outcome.performance;
        let changed = self
            .memory_monitor
            .observe(crate::memory_diagnostics::MemorySample {
                frame_index: outcome.frame_index,
                current_time,
                width,
                height,
                live_commit_bytes: performance.worker_live_commit_bytes,
                process_peak_commit_bytes: performance.worker_peak_commit_bytes,
                job_peak_commit_bytes: performance.worker_job_peak_commit_bytes,
                process_limit_bytes: self
                    .process
                    .as_ref()
                    .and_then(|p| p.process_memory_limit_bytes()),
            });
        if changed {
            let advisory = self.memory_advisory();
            if advisory["warnings"]
                .as_array()
                .is_some_and(|w| w.is_empty())
            {
                tracing::info!(trend = %advisory["trend"],
                    "resident worker memory advisory state changed: no active warning (missing telemetry is not recovery proof)");
            } else {
                tracing::warn!(
                    warnings = %advisory["warnings"],
                    trend = %advisory["trend"],
                    live_commit_bytes = ?performance.worker_live_commit_bytes,
                    live_limit_ratio = %advisory["live_limit_ratio"],
                    "resident worker memory advisory state changed (attribution unknown; not a leak verdict)"
                );
            }
        }
        outcome
    }

    pub fn render_frame(
        &mut self,
        frame_index: u32,
        current_time: i32,
        rgba: &[u8],
    ) -> io::Result<FrameOutcome> {
        self.render_frame_with_parameters(frame_index, current_time, rgba, None)
    }

    /// Renders one frame carrying the launch payload's parameters (v:2
    /// `render_frame` with a per-frame `parameters` attribute) but no custom-UI
    /// action. Thin delegate kept for callers that only drive parameters.
    pub fn render_frame_with_parameters(
        &mut self,
        frame_index: u32,
        current_time: i32,
        rgba: &[u8],
        parameters: Option<&[InteractiveParameter]>,
    ) -> io::Result<FrameOutcome> {
        self.render_frame_with_attributes(frame_index, current_time, rgba, parameters, None)
    }

    /// Renders one frame, optionally carrying per-frame dynamic attributes that
    /// override the launch configuration for this frame only through the v:2
    /// `render_frame` message (protocol §4.2.1): `parameters` (issue #107) and
    /// `ui_action` (issue #238). Each attribute rides the message in the same
    /// encoding as its one-shot argv form and goes through the identical
    /// broker-side validation before anything is sent, so an invalid value is a
    /// plain caller error and the session stays usable. With neither attribute
    /// a plain v:1 frame goes out.
    pub fn render_frame_with_attributes(
        &mut self,
        frame_index: u32,
        current_time: i32,
        rgba: &[u8],
        parameters: Option<&[InteractiveParameter]>,
        ui_action: Option<&RenderUiAction>,
    ) -> io::Result<FrameOutcome> {
        self.render_instance_frame(
            frame_index,
            current_time,
            rgba,
            parameters,
            ui_action,
            false,
        )
    }

    /// Negotiate before sending any independent request. Older workers fail
    /// explicitly without being asked to interpret a new render message.
    pub fn require_independent_cases(&mut self) -> io::Result<()> {
        if self.invalidation.is_some() {
            return Err(invalid("render session is invalidated"));
        }
        let sent = self
            .transport
            .send_message(r#"{"v":1,"type":"capabilities"}"#);
        if sent {
            if let FrameWait::Message(body) =
                self.await_frame_response(Instant::now() + self.frame_deadline)
            {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Capabilities {
                    v: u32,
                    #[serde(rename = "type")]
                    kind: String,
                    render_case: u32,
                }
                if serde_json::from_slice::<Capabilities>(&body).is_ok_and(|value| {
                    value.v == 1 && value.kind == "capabilities" && value.render_case == 1
                }) {
                    self.independent_cases = true;
                    self.response_limit
                        .store(4 * 1024 * 1024, std::sync::atomic::Ordering::Release);
                    return Ok(());
                }
            }
        }
        Err(self.invalidate(
            "independent_cases_unsupported",
            "worker did not advertise render_case v1".into(),
            true,
            POST_TERMINATION_COLLECT_TIMEOUT,
        ))
    }

    pub fn render_case(
        &mut self,
        case_index: u32,
        current_time: i32,
        rgba: &[u8],
        parameters: &[InteractiveParameter],
    ) -> io::Result<FrameOutcome> {
        if !self.independent_cases {
            return Err(invalid("render_case capability has not been negotiated"));
        }
        self.render_instance_frame(case_index, current_time, rgba, Some(parameters), None, true)
    }

    pub fn take_case_report(&mut self) -> Option<Value> {
        self.last_case_report.take()
    }

    pub fn worker_sha256(&self) -> Option<String> {
        self.process.as_ref().map(|process| {
            process
                .worker_sha256()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect()
        })
    }

    fn render_instance_frame(
        &mut self,
        frame_index: u32,
        current_time: i32,
        rgba: &[u8],
        parameters: Option<&[InteractiveParameter]>,
        ui_action: Option<&RenderUiAction>,
        fresh_case: bool,
    ) -> io::Result<FrameOutcome> {
        self.last_case_report = None;
        if let Some(invalidation) = &self.invalidation {
            return Err(invalid(format!(
                "render session is invalidated ({}): {}",
                invalidation.reason, invalidation.detail
            )));
        }
        // Between frames, a queued process-death event fails the frame before
        // any slot write; a queued message with no frame in flight is a
        // protocol violation.
        loop {
            match self.receiver.try_recv() {
                Ok(SessionEvent::ProcessExited) => self.process_exit_observed = true,
                Ok(SessionEvent::ReaderViolation) => {
                    return Err(self.invalidate(
                        "response_framing_violation",
                        format!("the worker broke the response framing before {frame_index}"),
                        true,
                        POST_TERMINATION_COLLECT_TIMEOUT,
                    ));
                }
                Ok(SessionEvent::Message(_)) => {
                    return Err(self.invalidate(
                        "unsolicited_response",
                        format!("a response arrived with no frame in flight before {frame_index}"),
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
                format!("the worker exited before frame {frame_index} was dispatched"),
                true,
                POST_TERMINATION_COLLECT_TIMEOUT,
            ));
        }
        if rgba.len() != self.geometry.input_slot_bytes() {
            return Err(invalid("input frame byte count does not match the session"));
        }
        if !fresh_case
            && self.still_primary_sha256.is_some_and(|expected| {
                let actual: [u8; 32] = Sha256::digest(rgba).into();
                actual != expected
            })
        {
            return Err(invalid(
                "still primary changed; reopen the session for a new source",
            ));
        }
        if current_time < 0 || current_time > self.total_time {
            return Err(invalid("frame time is outside the session's total time"));
        }
        let expected_generation = frame_index
            .checked_add(1)
            .ok_or_else(|| invalid("frame index overflows the generation counter"))?;
        // frame_index is a serial: reusing or rewinding it would recompute a
        // generation the output slot may already hold, letting a stale
        // frame_done pass the generation checks with old pixels. Reject the
        // dispatch (caller error; the session itself stays usable).
        if expected_generation <= self.last_output_generation {
            return Err(invalid(format!(
                "frame index {frame_index} does not advance the last completed generation {}",
                self.last_output_generation
            )));
        }
        // Encode and validate the per-frame attributes before any slot write,
        // so a rejected value leaves the transport state untouched. v:2 carries
        // the present attributes as presence-driven fields (protocol §4.2.1);
        // with neither, a plain v:1 frame goes out. Key order is irrelevant to
        // the worker's exact-key set check.
        let message = if parameters.is_none() && ui_action.is_none() {
            format!(
                "{{\"v\":1,\"type\":\"render_frame\",\"frame_index\":{frame_index},\
                 \"current_time\":{{\"value\":{current_time},\"scale\":{}}}}}",
                self.time_scale
            )
        } else {
            let mut message_value = json!({
                "v": 2,
                "type": if fresh_case { "render_case" } else { "render_frame" },
                "frame_index": frame_index,
                "current_time": {"value": current_time, "scale": self.time_scale},
            });
            let object = message_value
                .as_object_mut()
                .expect("object literal is an object");
            if let Some(parameters) = parameters {
                object.insert(
                    "parameters".into(),
                    Value::String(encode_interactive_payload(parameters)?),
                );
            }
            if let Some(ui_action) = ui_action {
                object.insert(
                    "ui_action".into(),
                    Value::String(ui_action.encode_ui_field()?),
                );
            }
            serde_json::to_string(&message_value).map_err(|error| invalid(error.to_string()))?
        };
        // The payload budget reserves additional space for frame metadata,
        // but the complete message bound is still enforced
        // here regardless: an oversized message must be a caller error before
        // any transport mutation, never a send failure that kills a healthy
        // session.
        if message.len() > MAX_MESSAGE_BYTES {
            return Err(invalid(
                "per-frame parameter message exceeds the protocol message cap",
            ));
        }
        let frame_started = Instant::now();
        let input_started = Instant::now();
        self.transport.write_input_slot(rgba);
        self.transport
            .write_header_u32(INPUT_GENERATION_OFFSET, expected_generation);
        let broker_input_write_ns = input_started.elapsed().as_nanos() as u64;
        if !self.transport.send_message(&message) {
            return Err(self.invalidate(
                "request_pipe_closed",
                "the session request pipe rejected a frame message".into(),
                true,
                POST_TERMINATION_COLLECT_TIMEOUT,
            ));
        }
        if parameters.is_some() {
            self.parameter_update_frames += 1;
        }
        // The worker may answer a single dispatched frame with more than one
        // control message: an expand that overruns the launch slot replies
        // resize_needed, the broker grows the shared section in place (protocol
        // §3, issue #262), and the worker then answers ok for the same frame.
        // Loop until a terminal (ok/error) status; a resize_needed grows and
        // waits for the follow-up without re-dispatching the frame. A legitimate
        // frame needs at most one grow (the worker reports its full required size
        // and renders exactly once into a private buffer), so a second
        // resize_needed for the same frame is a fail-closed protocol violation,
        // bounding section-allocation amplification from a buggy worker.
        let mut grows: u32 = 0;
        // One watchdog for the whole dispatched frame: a resize/grow handshake
        // (#262) reuses this instant across the resize wait, the grow work, and
        // the follow-up ok, so an expand frame cannot run for nearly two full
        // per-frame deadlines by resetting the clock at each control message.
        let frame_deadline_at = Instant::now() + self.frame_deadline;
        loop {
            let body = match self.await_frame_response(frame_deadline_at) {
                FrameWait::Message(body) => body,
                FrameWait::Deadline => {
                    return Err(self.invalidate(
                        "frame_deadline",
                        format!(
                            "frame {frame_index} exceeded the {}ms deadline",
                            self.frame_deadline.as_millis()
                        ),
                        true,
                        POST_TERMINATION_COLLECT_TIMEOUT,
                    ));
                }
                FrameWait::WorkerGone => {
                    // Reached on process death (watcher) or on reader disconnect
                    // (worker exit closing the pipe). Terminate the job so
                    // descendants are reaped promptly; an already-exited worker
                    // keeps its own exit code.
                    return Err(self.invalidate(
                        "worker_exited",
                        format!("the worker was gone before frame {frame_index} completed"),
                        true,
                        POST_TERMINATION_COLLECT_TIMEOUT,
                    ));
                }
                FrameWait::FramingViolation => {
                    return Err(self.invalidate(
                        "response_framing_violation",
                        format!("the worker broke the response framing during frame {frame_index}"),
                        true,
                        POST_TERMINATION_COLLECT_TIMEOUT,
                    ));
                }
            };
            let mut done: FrameDone = match serde_json::from_slice(&body) {
                Ok(done) => done,
                Err(error) => {
                    return Err(self.invalidate(
                        "malformed_frame_done",
                        format!("frame {frame_index} response did not parse strictly: {error}"),
                        true,
                        POST_TERMINATION_COLLECT_TIMEOUT,
                    ));
                }
            };
            if done.v != PROTOCOL_VERSION
                || done.kind
                    != if fresh_case {
                        "case_done"
                    } else {
                        "frame_done"
                    }
                || done.frame_index != frame_index
                || (fresh_case && done.status != "resize_needed" && done.case_cleanup != Some(true))
                || (!fresh_case && done.case_cleanup.is_some())
                || (!fresh_case && done.case_report.is_some())
                || (fresh_case
                    && done.status == "ok"
                    && !done.case_report.as_ref().is_some_and(Value::is_object))
            {
                return Err(self.invalidate(
                    "frame_done_mismatch",
                    format!(
                        "frame {frame_index} response carried v={} type={} frame_index={}",
                        done.v, done.kind, done.frame_index
                    ),
                    true,
                    POST_TERMINATION_COLLECT_TIMEOUT,
                ));
            }
            if fresh_case && done.status != "resize_needed" {
                self.last_case_report = done.case_report.take();
            }
            // The top-level width/height fields belong only to a resize_needed
            // response; deny_unknown_fields treats them as known for every status,
            // so reject them here on ok/error to keep the frame_done schema strict.
            let carries_resize_fields = done.width.is_some() || done.height.is_some();
            if done
                .missing_dependency
                .as_deref()
                .is_some_and(|name| !valid_dependency_basename(name))
            {
                return Err(self.invalidate(
                    "malformed_dependency_diagnostic",
                    format!("frame {frame_index} carried an unsafe dependency name"),
                    true,
                    POST_TERMINATION_COLLECT_TIMEOUT,
                ));
            }
            // Dropped rather than escalated: see `admissible_return_message`.
            if done
                .return_message
                .as_ref()
                .is_some_and(|message| !admissible_return_message(message))
            {
                done.return_message = None;
            }
            // Fail closed rather than drop: unlike `return_message` this is
            // the host's own claim about the frame, so a shape the worker
            // cannot legitimately produce (a zero exception code, a selector
            // name outside the worker's vocabulary, or a crash attached to an
            // error other than the 512 the guard substitutes for a fault) is a
            // protocol violation, not plug-in text to be discarded.
            if done.selector_crash.as_ref().is_some_and(|crash| {
                crash.exception_code == 0
                    || !admissible_selector_name(&crash.selector)
                    || done.render_error != SELECTOR_FAULT_SUBSTITUTE
            }) {
                return Err(self.invalidate(
                    "malformed_selector_crash",
                    format!("frame {frame_index} carried an invalid selector crash diagnostic"),
                    true,
                    POST_TERMINATION_COLLECT_TIMEOUT,
                ));
            }
            if done.malformed_route_mismatch(self.smart) {
                return Err(self.invalidate(
                    "malformed_route_mismatch",
                    format!("frame {frame_index} carried an invalid route mismatch diagnostic"),
                    true,
                    POST_TERMINATION_COLLECT_TIMEOUT,
                ));
            }
            match done.status.as_str() {
                "error" => {
                    if done.output.is_some()
                        || done.generation.is_some()
                        || done.render_error == 0
                        || (done.smart_output_untouched
                            && (!self.smart
                                || done.render_error != -6
                                || done.missing_dependency.is_some()
                                || done.return_message.is_some()
                                || done.selector_crash.is_some()))
                        || carries_resize_fields
                    {
                        return Err(self.invalidate(
                            "malformed_error_response",
                            format!(
                                "frame {frame_index} error response carried output/resize fields"
                            ),
                            true,
                            POST_TERMINATION_COLLECT_TIMEOUT,
                        ));
                    }
                    // The header invariants hold on every response, not only ok
                    // ones: an error response must leave the broker-owned static
                    // fields and the output generation untouched.
                    if let Err(detail) = self.validate_static_header() {
                        return Err(self.invalidate(
                            "frame_invariant_failure",
                            format!("frame {frame_index} (error response): {detail}"),
                            true,
                            POST_TERMINATION_COLLECT_TIMEOUT,
                        ));
                    }
                    if self.transport.read_header_u32(OUTPUT_GENERATION_OFFSET)
                        != self.last_output_generation
                    {
                        return Err(self.invalidate(
                            "frame_invariant_failure",
                            format!(
                                "frame {frame_index} error response advanced the output generation"
                            ),
                            true,
                            POST_TERMINATION_COLLECT_TIMEOUT,
                        ));
                    }
                    if let Some(mismatch) = &done.route_mismatch {
                        return Err(self.invalidate(
                            "smart_render_not_advertised",
                            format!("smart route requires PF_OutFlag2_SUPPORTS_SMART_RENDER; advertised_out_flags2={} (0x{:08x})",
                                mismatch.advertised_out_flags2, mismatch.advertised_out_flags2),
                            false, CLOSE_COLLECT_TIMEOUT,
                        ));
                    }
                    if is_fatal_session_error(done.render_error) {
                        // The worker reported a host-protection invariant failure
                        // and is running its own fail-closed teardown (setdown
                        // selectors, final report, exit 24). Wait boundedly for
                        // that exit instead of racing it with a job termination:
                        // collection terminates the job anyway if the worker does
                        // not leave within the timeout.
                        let dependency = done
                            .missing_dependency
                            .as_deref()
                            .map(|name| format!(", missing dependency {name}"))
                            .unwrap_or_default();
                        return Err(self.invalidate(
                            "worker_invariant_failure",
                            format!(
                                "frame {frame_index} reported the fatal session error {}{}",
                                done.render_error, dependency
                            ),
                            false,
                            CLOSE_COLLECT_TIMEOUT,
                        ));
                    }
                    // Frame-local diagnostic (protocol §4.3): the sequence state
                    // is still host-owned, so the session continues; whether to
                    // proceed is the caller's decision.
                    self.frames_errored += 1;
                    if done.smart_output_untouched {
                        self.smart_output_untouched_frames += 1;
                    }
                    let memory = self
                        .process
                        .as_ref()
                        .and_then(|process| process.memory_commit_snapshot());
                    let job_peak = self
                        .process
                        .as_ref()
                        .and_then(|process| process.job_peak_commit_bytes());
                    let outcome = FrameOutcome {
                        frame_index,
                        depth_provenance: None,
                        performance: FramePerformance {
                            broker_frame_wall_ns: frame_started.elapsed().as_nanos() as u64,
                            broker_input_write_ns,
                            worker_setup_ns: done
                                .performance
                                .as_ref()
                                .and_then(|p| p.worker_setup_ns),
                            worker_render_ns: done
                                .performance
                                .as_ref()
                                .and_then(|p| p.worker_render_ns),
                            render_selector_ns: done
                                .performance
                                .as_ref()
                                .and_then(|p| p.render_selector_ns),
                            worker_finalize_ns: done
                                .performance
                                .as_ref()
                                .and_then(|p| p.worker_finalize_ns),
                            worker_live_commit_bytes: memory.map(|snapshot| snapshot.0),
                            worker_peak_commit_bytes: memory.map(|snapshot| snapshot.1),
                            worker_job_peak_commit_bytes: job_peak,
                            ..FramePerformance::default()
                        },
                        status: if done.smart_output_untouched {
                            FrameStatus::SmartOutputUntouched
                        } else {
                            FrameStatus::FrameError {
                                render_error: done.render_error,
                                missing_dependency: done.missing_dependency,
                                return_message: done.return_message,
                                selector_crash: done.selector_crash,
                            }
                        },
                    };
                    return Ok(self.observe_frame_memory(current_time, outcome));
                }
                "ok" => {
                    let output_verify_started = Instant::now();
                    let (Some(output), Some(generation)) = (done.output, done.generation) else {
                        return Err(self.invalidate(
                            "malformed_ok_response",
                            format!("frame {frame_index} ok response missed output or generation"),
                            true,
                            POST_TERMINATION_COLLECT_TIMEOUT,
                        ));
                    };
                    // The `selector_crash` arm is belt-and-braces: the shape
                    // check above already refused any crash outside a 512.
                    if carries_resize_fields
                        || done.missing_dependency.is_some()
                        || done.smart_output_untouched
                        || done.selector_crash.is_some()
                    {
                        return Err(self.invalidate(
                            "malformed_ok_response",
                            format!("frame {frame_index} ok response carried resize fields"),
                            true,
                            POST_TERMINATION_COLLECT_TIMEOUT,
                        ));
                    }
                    if let Err(detail) = self.validate_ok_frame(
                        expected_generation,
                        &output,
                        generation,
                        done.render_error,
                    ) {
                        return Err(self.invalidate(
                            "frame_invariant_failure",
                            format!("frame {frame_index}: {detail}"),
                            true,
                            POST_TERMINATION_COLLECT_TIMEOUT,
                        ));
                    }
                    let depth_provenance = match output.depth_provenance(
                        self.geometry.pixel_format.bytes_per_pixel() as u32,
                        self.smart,
                    ) {
                        Ok(depth) => depth,
                        Err(detail) => {
                            return Err(self.invalidate(
                                "frame_invariant_failure",
                                format!("frame {frame_index}: {detail}"),
                                true,
                                POST_TERMINATION_COLLECT_TIMEOUT,
                            ));
                        }
                    };
                    // Read only the frame's actual packed bytes, not the whole
                    // launch slot: a shrink-output effect fills less than the
                    // slot, and the worker packs exactly these bytes (#261).
                    let actual_bytes = output.width as usize
                        * output.height as usize
                        * self.geometry.pixel_format.bytes_per_pixel() as usize;
                    // Both sides must agree on how much of the slot this frame
                    // occupies. Hashing those bytes twice per frame proved
                    // nothing beyond this agreement -- the worker computed its
                    // own hash, so it could never attest to its own honesty --
                    // and cost ~8 MiB of SHA-256 twice at 1080p (issue #690).
                    if output.packed_bytes != actual_bytes as u64 {
                        return Err(self.invalidate(
                            "output_extent_mismatch",
                            format!(
                                "frame {frame_index} reports {}x{} ({actual_bytes} bytes) but the worker packed {} bytes",
                                output.width, output.height, output.packed_bytes
                            ),
                            true,
                            POST_TERMINATION_COLLECT_TIMEOUT,
                        ));
                    }
                    let pixels = self
                        .transport
                        .read_output_slot(self.geometry.output_slot_offset(), actual_bytes);
                    self.frames_ok += 1;
                    self.last_output_generation = expected_generation;
                    let broker_output_verify_ns = output_verify_started.elapsed().as_nanos() as u64;
                    let memory = self
                        .process
                        .as_ref()
                        .and_then(|process| process.memory_commit_snapshot());
                    let job_peak = self
                        .process
                        .as_ref()
                        .and_then(|process| process.job_peak_commit_bytes());
                    let outcome = FrameOutcome {
                        frame_index,
                        depth_provenance,
                        performance: FramePerformance {
                            broker_frame_wall_ns: frame_started.elapsed().as_nanos() as u64,
                            broker_input_write_ns,
                            broker_output_verify_ns: Some(broker_output_verify_ns),
                            worker_setup_ns: done
                                .performance
                                .as_ref()
                                .and_then(|p| p.worker_setup_ns),
                            worker_render_ns: done
                                .performance
                                .as_ref()
                                .and_then(|p| p.worker_render_ns),
                            render_selector_ns: done
                                .performance
                                .as_ref()
                                .and_then(|p| p.render_selector_ns),
                            worker_finalize_ns: done
                                .performance
                                .as_ref()
                                .and_then(|p| p.worker_finalize_ns),
                            worker_live_commit_bytes: memory.map(|snapshot| snapshot.0),
                            worker_peak_commit_bytes: memory.map(|snapshot| snapshot.1),
                            worker_job_peak_commit_bytes: job_peak,
                            output_bytes: Some(actual_bytes as u64),
                        },
                        status: FrameStatus::Rendered {
                            pixels,
                            width: output.width,
                            height: output.height,
                            origin_x: output.origin_x,
                            origin_y: output.origin_y,
                        },
                    };
                    return Ok(self.observe_frame_memory(current_time, outcome));
                }
                "resize_needed" => {
                    // The effect rendered larger than the launch slot; the worker
                    // wrote nothing and left the generation untouched (#261). It
                    // carries only width/height. Bound the requested size so a
                    // misbehaving worker cannot force an unbounded re-open, and
                    // require it to actually exceed the current slot.
                    // The `selector_crash` arm is belt-and-braces: the shape
                    // check above already refused any crash outside a 512.
                    if done.output.is_some()
                        || done.generation.is_some()
                        || done.render_error != 0
                        || done.selector_crash.is_some()
                    {
                        return Err(self.invalidate(
                            "malformed_resize_response",
                            format!(
                                "frame {frame_index} resize_needed carried output/generation/error"
                            ),
                            true,
                            POST_TERMINATION_COLLECT_TIMEOUT,
                        ));
                    }
                    let (Some(width), Some(height)) = (done.width, done.height) else {
                        return Err(self.invalidate(
                            "malformed_resize_response",
                            format!("frame {frame_index} resize_needed missed width or height"),
                            true,
                            POST_TERMINATION_COLLECT_TIMEOUT,
                        ));
                    };
                    let requested_pixels = width as u64 * height as u64;
                    // Compare against the current output-slot capacity, not the
                    // render dimensions: a re-opened session already has a larger
                    // slot, and the worker only reports resize_needed when the
                    // output overruns that slot (#261).
                    let current_pixels = u64::from(self.geometry.output_capacity_width)
                        * u64::from(self.geometry.output_capacity_height);
                    if width == 0
                        || height == 0
                        || width > MAX_RESIZE_DIMENSION
                        || height > MAX_RESIZE_DIMENSION
                        || requested_pixels > MAX_RESIZE_PIXELS
                        || requested_pixels <= current_pixels
                    {
                        return Err(self.invalidate(
                            "resize_out_of_range",
                            format!(
                            "frame {frame_index} resize_needed {width}x{height} is out of range \
                             (current capacity {}x{})",
                            self.geometry.output_capacity_width,
                            self.geometry.output_capacity_height
                        ),
                            true,
                            POST_TERMINATION_COLLECT_TIMEOUT,
                        ));
                    }
                    // The header and generation must be untouched, like an error
                    // response: nothing was written to the slot.
                    if let Err(detail) = self.validate_static_header() {
                        return Err(self.invalidate(
                            "frame_invariant_failure",
                            format!("frame {frame_index} (resize response): {detail}"),
                            true,
                            POST_TERMINATION_COLLECT_TIMEOUT,
                        ));
                    }
                    if self.transport.read_header_u32(OUTPUT_GENERATION_OFFSET)
                        != self.last_output_generation
                    {
                        return Err(self.invalidate(
                            "frame_invariant_failure",
                            format!(
                                "frame {frame_index} resize response advanced the output generation"
                            ),
                            true,
                            POST_TERMINATION_COLLECT_TIMEOUT,
                        ));
                    }
                    // A legitimate frame grows at most once; a second resize_needed
                    // for the same frame is a fail-closed violation (bounds the
                    // section-allocation work a buggy worker can force).
                    grows += 1;
                    if grows > 1 {
                        return Err(self.invalidate(
                            "repeated_resize_needed",
                            format!("frame {frame_index} reported resize_needed more than once"),
                            true,
                            POST_TERMINATION_COLLECT_TIMEOUT,
                        ));
                    }
                    // Grow the shared section in place and wait for the worker's
                    // follow-up ok for this same frame (protocol §3, issue #262). The
                    // render lifecycle already ran once into the worker's private
                    // buffer, so this transfers those pixels into the larger slot
                    // instead of re-opening (which would replay SEQUENCE/FRAME setup
                    // and setdown). `?` invalidates the session on a grow failure.
                    self.grow_output_capacity(frame_index, width, height)?;
                    continue;
                }
                other => {
                    return Err(self.invalidate(
                        "unknown_frame_status",
                        format!("frame {frame_index} reported status {other:?}"),
                        true,
                        POST_TERMINATION_COLLECT_TIMEOUT,
                    ));
                }
            }
        }
    }
}
