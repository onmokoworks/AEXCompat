//! Fail-closed frame, diagnostic, and final-report validation.

use super::protocol::{FrameDepthProvenance, FrameDoneOutput, FrameReturnMessage};
use super::session::RenderSession;
use super::shared_memory::{
    DEPTH_CODE_OFFSET, FRAME_HEIGHT_OFFSET, FRAME_WIDTH_OFFSET, HEADER_MAGIC,
    LAYER_SLOT_COUNT_OFFSET, MAGIC_OFFSET, MAX_HEIGHT_OFFSET, MAX_WIDTH_OFFSET,
    OUTPUT_GENERATION_OFFSET, VERSION_OFFSET, depth_code,
};
use serde_json::{Value, json};

/// The worker's reserved session error codes that accompany a host-protection
/// invariant failure (`l2_main.cpp` `kSessionGenerationMismatch` ..
/// `kSessionOutputValidationError`) or a failed deferred SEQUENCE_SETUP
/// (`kSessionSequenceSetupFailed`, -47: the session can never render). The
/// worker exits fail-closed right after sending such a response, so the
/// broker must invalidate the session rather than surface them as reusable
/// frame-local diagnostics. Time-scale (-40), time-range (-46) and the
/// audio-passthrough ui_action refusal (-48, issue #1048) stay frame-local by
/// the worker's contract.
pub(super) fn is_fatal_session_error(render_error: i64) -> bool {
    matches!(render_error, -47 | -45..=-41)
}

/// The worker already filters `PF_OutData::return_msg`, but the worker is the
/// side the plug-in runs in, so the text is re-validated where it crosses into
/// the broker (issue #707): bounded by the SDK buffer, printable ASCII, no path
/// separator, and a selector name that looks like one the host emits. A
/// plug-in must not be able to put a private path into a report through a field
/// that exists only to be read by a human.
///
/// A message that fails this is dropped, not escalated. Unlike
/// `missing_dependency`, nothing decides anything on this text - discarding it
/// costs a sentence of diagnosis, while invalidating the session over it would
/// turn a plug-in's stray backslash into a render failure.
pub(super) fn admissible_return_message(message: &FrameReturnMessage) -> bool {
    // PF_MAX_EFFECT_MSG_LEN + 1 is 256, so the text cannot exceed 255 bytes.
    !message.text.is_empty()
        && message.text.len() <= 255
        && message
            .text
            .bytes()
            .all(|byte| (0x20..0x7F).contains(&byte) && byte != b'\\' && byte != b'/')
        && !message.selector.is_empty()
        && message.selector.len() <= 64
        && message
            .selector
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

/// What the worker's guarded selector call returns in place of a faulting
/// selector's result (`kAuditFailure`), and the only `render_error` a
/// `selector_crash` may accompany (issue #983).
pub(super) const SELECTOR_FAULT_SUBSTITUTE: i64 = 512;

pub(super) fn admissible_selector_name(selector: &str) -> bool {
    !selector.is_empty()
        && selector.len() <= 64
        && selector
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

pub(super) fn valid_dependency_basename(name: &str) -> bool {
    name.len() >= 5
        && name.len() <= 260
        && name.to_ascii_lowercase().ends_with(".dll")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Resize-output bounds mirroring the worker's `validate_output_extent`
/// (render_subsystem.cpp): each dimension <= 4096 and <= 16,777,216 pixels
/// total. The broker re-caps a resize_needed request so a misbehaving worker
/// cannot force an unbounded re-open (#261).
pub(super) const MAX_RESIZE_DIMENSION: u32 = 4096;
pub(super) const MAX_RESIZE_PIXELS: u64 = 16_777_216;

impl FrameDoneOutput {
    pub(super) fn depth_provenance(
        &self,
        requested_pixel_bytes: u32,
        smart_render: bool,
    ) -> Result<Option<FrameDepthProvenance>, &'static str> {
        let supplied = self.advertised_out_flags.is_some()
            || self.advertised_out_flags2.is_some()
            || self.advertised_depth_supported.is_some()
            || self.planned_dispatch_pixel_bytes.is_some()
            || self.dispatch_pixel_bytes.is_some();
        if !supplied {
            return Ok(None);
        }
        let (
            Some(advertised_out_flags),
            Some(advertised_out_flags2),
            Some(advertised_depth_supported),
        ) = (
            self.advertised_out_flags,
            self.advertised_out_flags2,
            self.advertised_depth_supported,
        )
        else {
            return Err("frame depth provenance is incomplete");
        };
        let valid_depth = |depth: u32| matches!(depth, 4 | 8 | 16);
        let deep = advertised_out_flags & (1 << 25) != 0;
        let supports_smart = advertised_out_flags2 & (1 << 10) != 0;
        let floating = advertised_out_flags2 & (1 << 12) != 0 && (smart_render || !supports_smart);
        let expected_plan = match requested_pixel_bytes {
            16 => {
                if floating {
                    16
                } else if deep {
                    8
                } else {
                    4
                }
            }
            8 => {
                if deep {
                    8
                } else if floating {
                    16
                } else {
                    4
                }
            }
            4 => 4,
            _ => return Err("requested frame depth is invalid"),
        };
        if self.planned_dispatch_pixel_bytes.is_some() != self.dispatch_pixel_bytes.is_some()
            || self
                .planned_dispatch_pixel_bytes
                .is_some_and(|depth| !valid_depth(depth))
            || self
                .dispatch_pixel_bytes
                .is_some_and(|depth| !valid_depth(depth))
            || (self.width != 0 && self.dispatch_pixel_bytes.is_none())
            || self
                .planned_dispatch_pixel_bytes
                .is_some_and(|depth| depth != expected_plan)
            || (self.planned_dispatch_pixel_bytes.is_some()
                && advertised_depth_supported
                    != (self.planned_dispatch_pixel_bytes == Some(requested_pixel_bytes)))
        {
            return Err("frame depth provenance contradicts the rendered frame");
        }
        Ok(Some(FrameDepthProvenance {
            advertised_out_flags,
            advertised_out_flags2,
            advertised_depth_supported,
            planned_dispatch_pixel_bytes: self.planned_dispatch_pixel_bytes,
            dispatch_pixel_bytes: self.dispatch_pixel_bytes,
        }))
    }
}

impl RenderSession {
    pub(super) fn validate_ok_frame(
        &self,
        expected_generation: u32,
        output: &FrameDoneOutput,
        generation: u32,
        render_error: i64,
    ) -> Result<(), String> {
        if render_error != 0 {
            return Err(format!("ok response carried render_error {render_error}"));
        }
        if !output.guards_intact {
            return Err("guard bytes were reported violated".into());
        }
        // A legally empty SmartFX result (#278): PreRender skipped the render
        // selector, so there are no pixels and the geometry is 0x0. The worker
        // flags it explicitly (a zero dimension without the flag stays an
        // invariant failure below). Validate the empty shape and the generation,
        // then accept it — there are no slot bytes to read.
        if output.empty_result {
            // Only SmartFX PreRender produces a legally empty result; a classic
            // session must never claim one. Enforce this broker-side too so a
            // buggy or compromised classic worker cannot pass a 0x0 frame off as
            // valid by setting the flag (the worker also keeps classic frames
            // from setting it).
            if !self.smart {
                return Err("a classic session reported an empty SmartFX result".into());
            }
            if output.width != 0 || output.height != 0 || output.rowbytes != 0 {
                return Err(format!(
                    "empty-result frame must be 0x0 with 0 rowbytes, got {}x{} rowbytes {}",
                    output.width, output.height, output.rowbytes
                ));
            }
            if output.pixel_format != self.geometry.pixel_format.report_name() {
                return Err(format!(
                    "output pixel format {} differs from the session {}",
                    output.pixel_format,
                    self.geometry.pixel_format.report_name()
                ));
            }
            if generation != expected_generation {
                return Err(format!(
                    "response generation {generation} differs from expected {expected_generation}"
                ));
            }
            if self.transport.read_header_u32(OUTPUT_GENERATION_OFFSET) != expected_generation {
                return Err("header output generation is stale".into());
            }
            // The worker stamps the frame dimensions into the header like a
            // normal frame; for an empty result they must read back as 0x0,
            // matching the non-empty path's frame-dimension check.
            if self.transport.read_header_u32(FRAME_WIDTH_OFFSET) != 0
                || self.transport.read_header_u32(FRAME_HEIGHT_OFFSET) != 0
            {
                return Err("header frame dimensions are not empty".into());
            }
            self.validate_static_header()?;
            return Ok(());
        }
        // A resize-output effect may render at any positive dimensions that
        // still fit the launch output slot (#261): shrink, or an expand small
        // enough to fit. An expand that overruns the slot arrives as a
        // "resize_needed" status instead, never here.
        let bpp = self.geometry.pixel_format.bytes_per_pixel();
        if output.width == 0 || output.height == 0 {
            return Err(format!(
                "output geometry {}x{} is empty",
                output.width, output.height
            ));
        }
        // A resized output (dimensions other than the render dimensions) must
        // obey the same per-dimension and total-pixel caps as the worker's
        // validate_output_extent, so a buggy or compromised worker cannot report
        // an absurd shape (e.g. 1000000x1) that happens to fit a large slot by
        // total bytes. A fixed-size output was already bounded at session open.
        let is_resize =
            output.width != self.geometry.width || output.height != self.geometry.height;
        if is_resize
            && (output.width > MAX_RESIZE_DIMENSION
                || output.height > MAX_RESIZE_DIMENSION
                || u64::from(output.width) * u64::from(output.height) > MAX_RESIZE_PIXELS)
        {
            return Err(format!(
                "resized output geometry {}x{} exceeds the resize bounds",
                output.width, output.height
            ));
        }
        let actual_bytes = u64::from(output.width) * u64::from(output.height) * u64::from(bpp);
        if actual_bytes > self.geometry.output_slot_bytes() as u64 {
            return Err(format!(
                "output geometry {}x{} overruns the session slot capacity {}x{}",
                output.width,
                output.height,
                self.geometry.output_capacity_width,
                self.geometry.output_capacity_height
            ));
        }
        if output.rowbytes != u64::from(output.width) * u64::from(bpp) {
            return Err(format!("output rowbytes {} is not packed", output.rowbytes));
        }
        if output.pixel_format != self.geometry.pixel_format.report_name() {
            return Err(format!(
                "output pixel format {} differs from the session {}",
                output.pixel_format,
                self.geometry.pixel_format.report_name()
            ));
        }
        if generation != expected_generation {
            return Err(format!(
                "response generation {generation} differs from expected {expected_generation}"
            ));
        }
        if self.transport.read_header_u32(OUTPUT_GENERATION_OFFSET) != expected_generation {
            return Err("header output generation is stale".into());
        }
        self.validate_static_header()?;
        // The worker writes the frame's actual (possibly resized) dimensions to
        // these headers (#261), so they must match the reported output, not the
        // launch max.
        if self.transport.read_header_u32(FRAME_WIDTH_OFFSET) != output.width
            || self.transport.read_header_u32(FRAME_HEIGHT_OFFSET) != output.height
        {
            return Err("frame dimension header does not match the reported output".into());
        }
        Ok(())
    }

    pub(super) fn validate_static_header(&self) -> Result<(), String> {
        if self.transport.read_header_u32(MAGIC_OFFSET) != HEADER_MAGIC
            || self.transport.read_header_u32(VERSION_OFFSET) != self.geometry.header_version()
            || self.transport.read_header_u32(DEPTH_CODE_OFFSET)
                != depth_code(self.geometry.pixel_format)
            || self.transport.read_header_u32(MAX_WIDTH_OFFSET) != self.geometry.width
            || self.transport.read_header_u32(MAX_HEIGHT_OFFSET) != self.geometry.height
            || self.transport.read_header_u32(LAYER_SLOT_COUNT_OFFSET)
                != self.geometry.layer_slot_count
        {
            return Err("static session header was mutated".into());
        }
        Ok(())
    }
}

/// The validated source of truth for a render session's close report.  A
/// non-owned global suite lease is observable but not a host ownership fault;
/// callers may retain the rendered image only for that explicitly proven case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FinalReportValidation {
    Clean,
    CleanWithSuiteLeaseWarning {
        suite_acquires: u64,
        suite_releases: u64,
        live_suite_lease_count: u64,
    },
}

/// Bounded names for a rejected close.  They intentionally carry no worker
/// strings or paths, so the wrapper can expose useful failure evidence without
/// turning a worker-controlled report into an unbounded diagnostic channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseReportInvariant {
    CloseInvalidated,
    WorkerNotOk,
    FinalReportMissing,
    Status,
    GlobalSetdownError,
    GuardBytes,
    SuiteLeaseWarningMetadata,
    MissingSuiteFaultEvidence,
    SuiteFaultObserved,
    SuiteLeaseCounts,
    SuiteLeaseList,
    UnexpectedLiveSuiteLease,
    HandleLifetimes,
    WorldLifetimes,
    ParameterCheckouts,
    ClassicRenderError,
    ClassicSequenceSetup,
    ClassicSequenceSetdown,
    SmartSessionMode,
    SmartRenderError,
    SmartSequenceSetup,
    SmartSequenceSetdown,
}

impl CloseReportInvariant {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::CloseInvalidated => "close_invalidated",
            Self::WorkerNotOk => "worker_not_ok",
            Self::FinalReportMissing => "final_report_missing",
            Self::Status => "status",
            Self::GlobalSetdownError => "global_setdown_error",
            Self::GuardBytes => "guard_bytes_intact",
            Self::SuiteLeaseWarningMetadata => "suite_lease_warning_metadata",
            Self::MissingSuiteFaultEvidence => "missing_suite_fault_evidence",
            Self::SuiteFaultObserved => "suite_fault_observed",
            Self::SuiteLeaseCounts => "suite_lease_counts",
            Self::SuiteLeaseList => "live_suite_leases",
            Self::UnexpectedLiveSuiteLease => "unexpected_live_suite_lease",
            Self::HandleLifetimes => "handle_lifetimes_balanced",
            Self::WorldLifetimes => "world_lifetimes_balanced",
            Self::ParameterCheckouts => "param_checkouts_balanced",
            Self::ClassicRenderError => "render_error",
            Self::ClassicSequenceSetup => "persistent_sequence_setup_error",
            Self::ClassicSequenceSetdown => "persistent_sequence_setdown_error",
            Self::SmartSessionMode => "session_mode",
            Self::SmartRenderError => "session_render_error",
            Self::SmartSequenceSetup => "session_sequence_setup_error",
            Self::SmartSequenceSetdown => "session_sequence_setdown_error",
        }
    }
}

/// Validates the final report used by both `RenderSession::close` and the
/// length-one classic wrapper.  Missing fields and an unproven lease warning
/// fail closed; the typed result prevents wrappers from independently
/// re-implementing (and drifting from) the suite-lease exception.
pub(crate) fn validate_final_report(
    report: &Value,
    smart: bool,
) -> Result<FinalReportValidation, CloseReportInvariant> {
    validate_final_report_mode(report, smart, FinalReportMode::Normal)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FinalReportMode {
    Normal,
    AbandonedSmartOutputUntouched,
}

fn validate_final_report_mode(
    report: &Value,
    smart: bool,
    mode: FinalReportMode,
) -> Result<FinalReportValidation, CloseReportInvariant> {
    if report.get("status") != Some(&json!("render_completed")) {
        return Err(CloseReportInvariant::Status);
    }
    if report.get("global_setdown_error") != Some(&json!(0)) {
        return Err(CloseReportInvariant::GlobalSetdownError);
    }
    if report.get("guard_bytes_intact") != Some(&Value::Bool(true)) {
        return Err(CloseReportInvariant::GuardBytes);
    }
    let lease_validation = validate_suite_lease_state(report)?;
    if report.get("handle_lifetimes_balanced") != Some(&Value::Bool(true)) {
        return Err(CloseReportInvariant::HandleLifetimes);
    }
    if !validate_world_teardown(report) {
        return Err(CloseReportInvariant::WorldLifetimes);
    }
    if report.get("param_checkouts_balanced") != Some(&Value::Bool(true)) {
        return Err(CloseReportInvariant::ParameterCheckouts);
    }
    if smart {
        if report.get("session_mode") != Some(&Value::Bool(true)) {
            return Err(CloseReportInvariant::SmartSessionMode);
        }
        if report.get("session_render_error") != Some(&json!(0)) {
            return Err(CloseReportInvariant::SmartRenderError);
        }
        if mode == FinalReportMode::AbandonedSmartOutputUntouched
            && (report.get("pre_render_error") != Some(&json!(0))
                || report.get("smart_render_selector_error") != Some(&json!(0))
                || report.get("smart_render_error") != Some(&json!(-6))
                || report.get("output_pixels_valid") != Some(&Value::Bool(false))
                || report.get("empty_result_rect") != Some(&Value::Bool(false))
                || report.get("result_rects_valid") != Some(&Value::Bool(true)))
        {
            return Err(CloseReportInvariant::SmartRenderError);
        }
        if report.get("session_sequence_setup_error") != Some(&json!(0)) {
            return Err(CloseReportInvariant::SmartSequenceSetup);
        }
        if report.get("session_sequence_setdown_error") != Some(&json!(0)) {
            return Err(CloseReportInvariant::SmartSequenceSetdown);
        }
        // The typed lease validator above is render-path independent: an
        // explicit, non-faulting, count-consistent residual lease is contained
        // by worker exit on SmartFX just as it is on the classic length-one
        // path. All malformed or faulting evidence still fails closed there.
    } else {
        if report.get("render_error") != Some(&json!(0)) {
            return Err(CloseReportInvariant::ClassicRenderError);
        }
        if report.get("persistent_sequence_setup_error") != Some(&json!(0)) {
            return Err(CloseReportInvariant::ClassicSequenceSetup);
        }
        if report.get("persistent_sequence_setdown_error") != Some(&json!(0)) {
            return Err(CloseReportInvariant::ClassicSequenceSetdown);
        }
    }
    Ok(lease_validation)
}

/// Bounded warning projection shared by hand-built result summaries.
pub(crate) fn propagate_world_reclamation(source: &Value, destination: &mut Value) {
    destination["plugin_world_leak_warning"] = source
        .get("plugin_world_leak_warning")
        .and_then(Value::as_bool)
        .map_or(Value::Null, Value::Bool);
    for field in [
        "plugin_leaked_worlds_reclaimed",
        "plugin_leaked_world_bytes_reclaimed",
    ] {
        destination[field] = source
            .get(field)
            .and_then(Value::as_u64)
            .map_or(Value::Null, |n| json!(n));
    }
}

/// Balance includes host reclamation after GLOBAL_SETDOWN; disposed counts only
/// plug-in disposal. Live worlds during frames are allowed, never reclaimed.
/// AE's reclamation timing has not been oracle-verified.
pub(crate) fn validate_world_teardown(report: &Value) -> bool {
    if report.get("world_lifetimes_balanced") != Some(&json!(true)) {
        return false;
    }
    let fields = [
        "plugin_leaked_worlds_reclaimed",
        "plugin_leaked_world_bytes_reclaimed",
        "plugin_world_leak_warning",
    ];
    if fields.iter().all(|key| report.get(key).is_none()) {
        return report
            .get("invalid_world_operations")
            .is_none_or(|v| v == &json!(0)); // Legacy worker reports, before the reclamation extension.
    }
    let number = |key| report.get(key).and_then(Value::as_u64);
    let (Some(reclaimed), Some(bytes), Some(created), Some(disposed)) = (
        number(fields[0]),
        number(fields[1]),
        number("worlds_created"),
        number("worlds_disposed"),
    ) else {
        return false;
    };
    report.get(fields[2]) == Some(&json!(reclaimed != 0))
        && (reclaimed == 0) == (bytes == 0)
        && disposed.checked_add(reclaimed) == Some(created)
        && number("live_world_count") == Some(0)
        && number("live_world_bytes") == Some(0)
        && number("invalid_world_operations") == Some(0)
}

fn validate_suite_lease_state(
    report: &Value,
) -> Result<FinalReportValidation, CloseReportInvariant> {
    let warning = report.get("suite_lease_warning").and_then(Value::as_bool);
    let fault_observed = report.get("suite_fault_observed").and_then(Value::as_bool);
    let live_count = report.get("live_suite_lease_count").and_then(Value::as_u64);
    let leases = report.get("live_suite_leases").and_then(Value::as_str);
    match report.get("suite_leases_balanced") {
        Some(Value::Bool(true)) => {
            if warning == Some(true)
                || fault_observed == Some(true)
                || live_count.is_some_and(|count| count != 0)
            {
                return Err(CloseReportInvariant::UnexpectedLiveSuiteLease);
            }
            if leases.is_some_and(|leases| !leases.is_empty()) {
                return Err(CloseReportInvariant::UnexpectedLiveSuiteLease);
            }
            Ok(FinalReportValidation::Clean)
        }
        Some(Value::Bool(false)) => {
            if warning != Some(true) {
                return Err(CloseReportInvariant::SuiteLeaseWarningMetadata);
            }
            match fault_observed {
                Some(false) => {}
                Some(true) => return Err(CloseReportInvariant::SuiteFaultObserved),
                None => return Err(CloseReportInvariant::MissingSuiteFaultEvidence),
            }
            let acquires = report.get("suite_acquires").and_then(Value::as_u64);
            let releases = report.get("suite_releases").and_then(Value::as_u64);
            let live_suite_reference_count = report
                .get("live_suite_reference_count")
                .and_then(Value::as_u64);
            let (
                Some(acquires),
                Some(releases),
                Some(live_suite_lease_count),
                Some(live_suite_reference_count),
                Some(leases),
            ) = (
                acquires,
                releases,
                live_count,
                live_suite_reference_count,
                leases,
            )
            else {
                return Err(CloseReportInvariant::SuiteLeaseWarningMetadata);
            };
            let Some(residual_suite_references) = acquires.checked_sub(releases) else {
                return Err(CloseReportInvariant::SuiteLeaseCounts);
            };
            let (parsed_entry_count, parsed_reference_count) =
                parse_canonical_live_suite_leases(leases)?;
            if live_suite_lease_count == 0
                || parsed_entry_count != live_suite_lease_count
                || parsed_reference_count != live_suite_reference_count
                || parsed_reference_count != residual_suite_references
            {
                return Err(CloseReportInvariant::SuiteLeaseCounts);
            }
            Ok(FinalReportValidation::CleanWithSuiteLeaseWarning {
                suite_acquires: acquires,
                suite_releases: releases,
                live_suite_lease_count,
            })
        }
        _ => Err(CloseReportInvariant::SuiteLeaseWarningMetadata),
    }
}

/// Parse the only accepted representation of `SuiteLeaseTracker::live_summary`:
/// `name@version=count;...`.  The producer writes map keys and integer values
/// directly, so delimiters, whitespace padding, duplicate normalized keys and
/// non-canonical decimal spellings are never emitted by a valid worker report.
/// Keep this parser private to the close validator: callers must not turn the
/// worker-controlled summary into a diagnostic payload.
fn parse_canonical_live_suite_leases(summary: &str) -> Result<(u64, u64), CloseReportInvariant> {
    if summary.is_empty() || summary.len() > 512 || !summary.is_ascii() {
        return Err(CloseReportInvariant::SuiteLeaseList);
    }

    let mut entry_count = 0u64;
    let mut reference_count = 0u64;
    let mut normalized_keys = std::collections::BTreeSet::new();
    for entry in summary.split(';') {
        let Some((key, count_text)) = entry.split_once('=') else {
            return Err(CloseReportInvariant::SuiteLeaseList);
        };
        if entry.is_empty() || count_text.contains('=') {
            return Err(CloseReportInvariant::SuiteLeaseList);
        }
        let Some((name, version_text)) = key.split_once('@') else {
            return Err(CloseReportInvariant::SuiteLeaseList);
        };
        if key.matches('@').count() != 1
            || !canonical_suite_name(name)
            || canonical_i32(version_text).is_none()
        {
            return Err(CloseReportInvariant::SuiteLeaseList);
        }
        let Some(count) = canonical_u64(count_text) else {
            return Err(CloseReportInvariant::SuiteLeaseList);
        };
        if count == 0 {
            return Err(CloseReportInvariant::SuiteLeaseList);
        }
        let normalized_key = format!("{}@{}", name.to_ascii_lowercase(), version_text);
        if !normalized_keys.insert(normalized_key) {
            return Err(CloseReportInvariant::SuiteLeaseList);
        }
        entry_count = entry_count
            .checked_add(1)
            .ok_or(CloseReportInvariant::SuiteLeaseCounts)?;
        reference_count = reference_count
            .checked_add(count)
            .ok_or(CloseReportInvariant::SuiteLeaseCounts)?;
    }
    Ok((entry_count, reference_count))
}

fn canonical_suite_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(' ')
        && !name.ends_with(' ')
        && !name.contains("  ")
        && name.bytes().all(|byte| {
            (byte.is_ascii_graphic() && !matches!(byte, b'@' | b'=' | b';')) || byte == b' '
        })
}

fn canonical_i32(text: &str) -> Option<i32> {
    if text.is_empty() || text == "-0" {
        return None;
    }
    let value = text.parse::<i32>().ok()?;
    (value.to_string() == text).then_some(value)
}

fn canonical_u64(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value = text.parse::<u64>().ok()?;
    (value.to_string() == text).then_some(value)
}

/// Validates a serialized close summary for consumers that did not retain the
/// `RenderSession` object.  This deliberately does not trust the convenience
/// `session_clean` bit: the final report plus worker/invalidation boundary is
/// the canonical verdict and preserves a valid global-lifetime lease warning.
pub(crate) fn validate_close_report(
    close: &Value,
    smart: bool,
) -> Result<FinalReportValidation, CloseReportInvariant> {
    if close.get("invalidated") != Some(&Value::Bool(false)) {
        return Err(CloseReportInvariant::CloseInvalidated);
    }
    if close
        .get("worker")
        .and_then(|worker| worker.get("classification"))
        .and_then(Value::as_str)
        != Some("ok")
    {
        return Err(CloseReportInvariant::WorkerNotOk);
    }
    let report = close
        .get("final_report")
        .filter(|value| value.is_object())
        .ok_or(CloseReportInvariant::FinalReportMissing)?;
    validate_final_report(report, smart)
}

/// Validates a discarded Smart attempt whose only frame outcome was the
/// broker-authenticated untouched-output condition. No pixels from this
/// attempt are accepted; this authorization only permits one fresh Classic
/// attempt under the caller's unchanged request.
pub fn validate_abandoned_smart_untouched_close(close: &Value) -> Result<(), &'static str> {
    if close.get("invalidated") != Some(&Value::Bool(false)) {
        return Err("close_invalidated");
    }
    if close
        .pointer("/worker/classification")
        .and_then(Value::as_str)
        != Some("ok")
    {
        return Err("worker_not_ok");
    }
    if close.get("frames_errored").and_then(Value::as_u64) != Some(1)
        || close
            .get("smart_output_untouched_frames")
            .and_then(Value::as_u64)
            != Some(1)
    {
        return Err("unexpected_frame_history");
    }
    let report = close.get("final_report").ok_or("final_report_missing")?;
    validate_final_report_mode(report, true, FinalReportMode::AbandonedSmartOutputUntouched)
        .map(|_| ())
        .map_err(CloseReportInvariant::as_str)
}

/// Authorizes one fresh Classic attempt after the Smart worker was terminated
/// by Windows heap-corruption detection during Smart Render, or after its valid
/// frame reply but before it read the close request. The same exact crash after
/// close delivery is eligible only when no final report was produced. No pixels
/// or report from the crashed process are accepted. This is kept deliberately
/// narrower than a generic crash fallback: transport failures, host invariant
/// exits, other exception codes, and other close-time crashes remain terminal.
pub fn validate_abandoned_smart_heap_corruption_close(close: &Value) -> Result<(), &'static str> {
    const STATUS_HEAP_CORRUPTION: u64 = 0xC000_0374;

    if close.get("render_path").and_then(Value::as_str) != Some("smart") {
        return Err("not_smart_render");
    }
    let invalidated_reason = close
        .pointer("/invalidated_reason/reason")
        .and_then(Value::as_str);
    if close.get("invalidated") != Some(&Value::Bool(true))
        || !matches!(
            invalidated_reason,
            Some("worker_exited" | "premature_exit" | "worker_exited_during_close")
        )
    {
        return Err("not_worker_exit");
    }
    if close
        .pointer("/worker/classification")
        .and_then(Value::as_str)
        != Some("crashed")
        || close.pointer("/worker/exit_code").and_then(Value::as_u64)
            != Some(STATUS_HEAP_CORRUPTION)
    {
        return Err("not_heap_corruption");
    }
    let diagnostics = close
        .pointer("/worker/diagnostics")
        .and_then(Value::as_object)
        .ok_or("worker_diagnostics_missing")?;
    let smart_stage = |key: &str| {
        matches!(
            diagnostics.get(key).and_then(Value::as_str),
            Some("smart_render" | "smart_render_cpu")
        )
    };
    if !smart_stage("failure_stage") && !smart_stage("active_stage") {
        return Err("not_smart_render_stage");
    }
    if close.get("final_report") != Some(&Value::Null) {
        return Err("unexpected_final_report");
    }
    if close.get("session_clean") != Some(&Value::Bool(false))
        || close.get("frames_ok").and_then(Value::as_u64).is_none()
        || close.get("frames_errored").and_then(Value::as_u64) != Some(0)
    {
        return Err("unexpected_crash_history");
    }
    Ok(())
}

/// Public close gate for a completed session whose pixels may be published.
/// It reuses the canonical report validator rather than trusting the summary
/// `session_clean` convenience bit.
pub fn validate_completed_session_close(close: &Value, smart: bool) -> Result<(), &'static str> {
    validate_close_report(close, smart)
        .map(|_| ())
        .map_err(CloseReportInvariant::as_str)
}

#[cfg(test)]
pub(super) fn final_report_clean(report: &Value, smart: bool) -> bool {
    validate_final_report(report, smart).is_ok()
}
