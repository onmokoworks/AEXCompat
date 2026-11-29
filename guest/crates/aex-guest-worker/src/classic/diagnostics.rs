use aex_abi::x86_64_windows as abi;
use serde::Serialize;
use std::collections::BTreeMap;
use thiserror::Error;

use crate::backend::{
    ExecutionTrace, GuestError, TraceStateValue, TraceWatchSpec, UnsupportedSuiteCall,
};
use crate::gpu_lifecycle::{GpuRenderDiagnostic, GpuRuntimeBackendKind, LifecycleFailure};

use super::abi_constants::{
    CLEANUP_GUEST_ERROR, CMD_GLOBAL_SETUP, CMD_PARAMS_SETUP, MAX_FAILURE_SUITE_REQUESTS,
    MAX_FAILURE_UNSUPPORTED_SUITE_CALLS, read_i32, read_u32, read_u64, write_u64,
};
use super::{
    ClassicHost, MAX_FAILURE_CRASH_SNAPSHOT_BYTES, MAX_FAILURE_SUITE_REQUEST_BYTES,
    MAX_FAILURE_TEXT_BYTES,
};
#[derive(Debug, Error)]
pub enum ClassicError {
    #[error(transparent)]
    Guest(#[from] GuestError),
    #[error("selector {selector} failed in guest: {source}")]
    SelectorGuest {
        selector: &'static str,
        source: GuestError,
    },
    #[error("selector {selector} returned {error}")]
    Selector { selector: &'static str, error: i32 },
    #[error("invalid frame input: {0}")]
    Input(String),
    /// A `PF_Cmd_ARBITRARY_CALLBACK` round trip (COPY/DISPOSE) the host
    /// issued on the plug-in's behalf did not produce the contract result.
    #[error("arbitrary parameter id={id} {operation} failed: {message}")]
    Arbitrary {
        operation: &'static str,
        id: i16,
        message: String,
    },
    /// Two independent failures from one lifecycle step. `primary` keeps the
    /// error whose kind (guest crash, selector code) categorizes the failure;
    /// `secondary` stays visible in the message instead of being dropped.
    #[error("{primary}; additionally: {secondary}")]
    Compound {
        primary: Box<ClassicError>,
        secondary: Box<ClassicError>,
    },
}

impl ClassicError {
    /// The selector error code this failure carries, looking through a
    /// compound failure to its primary error.
    pub fn selector_error_code(&self) -> Option<i32> {
        match self {
            ClassicError::Selector { error, .. } => Some(*error),
            ClassicError::Compound { primary, .. } => primary.selector_error_code(),
            _ => None,
        }
    }
}

pub(super) fn combine_failures(failures: Vec<ClassicError>) -> Result<(), ClassicError> {
    match failures
        .into_iter()
        .reduce(|primary, secondary| ClassicError::Compound {
            primary: Box::new(primary),
            secondary: Box::new(secondary),
        }) {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Settles a render against the disposal of its arbitrary value copies.
/// A finished render stays finished: its DISPOSE failures are handed to
/// `record` as messages, mirroring the minihost `ArbitraryValuesScope`, which
/// discards the DISPOSE result and only counts it (AE ignores the arbitrary
/// callback's return code). A failed render keeps its own error primary, with
/// the disposal failures attached as the secondary so neither is dropped.
pub(super) fn settle_render_disposal<T>(
    result: Result<T, ClassicError>,
    failures: Vec<ClassicError>,
    record: impl FnOnce(&mut T, Vec<String>),
) -> Result<T, ClassicError> {
    match result {
        Ok(mut value) => {
            record(
                &mut value,
                failures.iter().map(ToString::to_string).collect(),
            );
            Ok(value)
        }
        Err(primary) => match combine_failures(failures) {
            Ok(()) => Err(primary),
            Err(secondary) => Err(ClassicError::Compound {
                primary: Box::new(primary),
                secondary: Box::new(secondary),
            }),
        },
    }
}

/// Settles `GLOBAL_SETDOWN` against the arbitrary disposal that preceded it.
/// The minihost fails global teardown on either, so both stay errors here; a
/// GLOBAL_SETDOWN failure (its error code, or a guest crash) is the primary
/// so `selector_error_code` reports it, and the disposal failure rides along
/// as the secondary, never instead of it.
pub(super) fn settle_global_setdown(
    setdown: Result<i32, ClassicError>,
    cleanup: Result<(), ClassicError>,
) -> Result<i32, ClassicError> {
    match (setdown, cleanup) {
        (setdown, Ok(())) => setdown,
        (Ok(0), Err(cleanup)) => Err(cleanup),
        (Ok(error), Err(cleanup)) => Err(ClassicError::Compound {
            primary: Box::new(ClassicError::Selector {
                selector: "GLOBAL_SETDOWN",
                error,
            }),
            secondary: Box::new(cleanup),
        }),
        (Err(setdown), Err(cleanup)) => Err(ClassicError::Compound {
            primary: Box::new(setdown),
            secondary: Box::new(cleanup),
        }),
    }
}

#[derive(Debug, Serialize)]
pub struct FailureReport {
    pub schema_version: u32,
    pub execution_backend: &'static str,
    pub error: String,
    pub gpu: GpuRenderDiagnostic,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub return_message: Option<String>,
    pub suite_requests: Vec<String>,
    pub unsupported_suite_calls: Vec<UnsupportedSuiteCall>,
    pub dropped_unsupported_suite_calls: u64,
}

#[derive(Debug, Serialize)]
pub struct ResidentFailureDiagnostic {
    pub schema_version: u32,
    pub stage: &'static str,
    pub execution_backend: &'static str,
    pub category: &'static str,
    pub selector: Option<&'static str>,
    pub error_code: Option<i32>,
    pub message: String,
    pub crash_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crash_snapshot: Option<serde_json::Value>,
    pub suite_requests: Vec<String>,
    pub dropped_suite_requests: u64,
    pub unsupported_suite_calls: Vec<UnsupportedSuiteCall>,
    pub dropped_unsupported_suite_calls: u64,
}

#[derive(Debug, Serialize)]
pub struct ResidentCloseReport {
    pub schema_version: u32,
    pub execution_backend: &'static str,
    pub frames_rendered: u64,
    pub frame_setdown_error: i32,
    pub sequence_setdown_error: i32,
    pub global_setdown_error: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub global_setdown_diagnostic: Option<ResidentFailureDiagnostic>,
    pub suite_requests: Vec<String>,
    pub unsupported_suite_calls: Vec<UnsupportedSuiteCall>,
    pub dropped_unsupported_suite_calls: u64,
    pub session_clean: bool,
}

impl ClassicHost {
    pub(crate) fn flush_guest_console_diagnostics(&mut self) -> Result<(), ClassicError> {
        self.engine.flush_guest_console_diagnostics()?;
        Ok(())
    }

    pub fn failure_report(&self, error: &ClassicError) -> FailureReport {
        let mut return_message = [0u8; abi::OUT_RETURN_MSG_SIZE];
        let return_message = self
            .engine
            .read(
                self.output + abi::OUT_RETURN_MSG_OFFSET as u64,
                &mut return_message,
            )
            .ok()
            .and_then(|_| decode_return_message(&return_message));
        FailureReport {
            schema_version: 1,
            execution_backend: self.engine.backend_name(),
            error: error.to_string(),
            gpu: self.last_gpu_diagnostic.clone(),
            return_message,
            suite_requests: self.engine.suite_requests().to_vec(),
            unsupported_suite_calls: self.engine.unsupported_suite_calls().to_vec(),
            dropped_unsupported_suite_calls: self.engine.dropped_unsupported_suite_calls(),
        }
    }

    pub fn resident_failure_diagnostic(
        &self,
        stage: &'static str,
        error: &ClassicError,
    ) -> ResidentFailureDiagnostic {
        if let ClassicError::Compound { primary, secondary } = error {
            let mut diagnostic = self.resident_failure_diagnostic(stage, primary);
            diagnostic.message = bounded_failure_text(&format!(
                "{}; additionally: {secondary}",
                diagnostic.message
            ));
            return diagnostic;
        }
        let (category, selector, error_code, message, crash_reason, crash_snapshot) = match error {
            ClassicError::Guest(source) => (
                source.diagnostic_category(),
                None,
                None,
                source.diagnostic_message(),
                source.crash_reason().map(str::to_owned),
                source.crash_snapshot(),
            ),
            ClassicError::SelectorGuest { selector, source } => (
                source.diagnostic_category(),
                Some(*selector),
                None,
                source.diagnostic_message(),
                source.crash_reason().map(str::to_owned),
                source.crash_snapshot(),
            ),
            ClassicError::Selector { selector, error } => (
                "selector",
                Some(*selector),
                Some(*error),
                format!("selector {selector} returned {error}"),
                None,
                None,
            ),
            ClassicError::Input(message) => ("input", None, None, message.clone(), None, None),
            ClassicError::Arbitrary { .. } => {
                ("arbitrary", None, None, error.to_string(), None, None)
            }
            ClassicError::Compound { .. } => unreachable!("compound failures are unwrapped above"),
        };
        let suite_requests = self.engine.suite_requests();
        let unsupported_suite_calls = self.engine.unsupported_suite_calls();
        ResidentFailureDiagnostic {
            schema_version: 1,
            stage,
            execution_backend: self.engine.backend_name(),
            category,
            selector,
            error_code,
            message: bounded_failure_text(&message),
            crash_reason: crash_reason.map(|reason| bounded_failure_text(&reason)),
            crash_snapshot: crash_snapshot.map(bounded_crash_snapshot),
            suite_requests: suite_requests
                .iter()
                .take(MAX_FAILURE_SUITE_REQUESTS)
                .map(|request| bounded_text(request, MAX_FAILURE_SUITE_REQUEST_BYTES))
                .collect(),
            dropped_suite_requests: suite_requests
                .len()
                .saturating_sub(MAX_FAILURE_SUITE_REQUESTS)
                as u64,
            unsupported_suite_calls: unsupported_suite_calls
                .iter()
                .take(MAX_FAILURE_UNSUPPORTED_SUITE_CALLS)
                .cloned()
                .collect(),
            dropped_unsupported_suite_calls: self
                .engine
                .dropped_unsupported_suite_calls()
                .saturating_add(
                    unsupported_suite_calls
                        .len()
                        .saturating_sub(MAX_FAILURE_UNSUPPORTED_SUITE_CALLS)
                        as u64,
                ),
        }
    }

    pub fn trace_setup_selector(
        &mut self,
        selector_name: &str,
    ) -> Result<ExecutionTrace, ClassicError> {
        let selector = match selector_name {
            "GLOBAL_SETUP" => CMD_GLOBAL_SETUP,
            "PARAMS_SETUP" => {
                let error = self
                    .invoke(CMD_GLOBAL_SETUP)
                    .map_err(|source| selector_guest_error("GLOBAL_SETUP", source))?
                    as i32;
                if error != 0 {
                    return Err(ClassicError::Selector {
                        selector: "GLOBAL_SETUP",
                        error,
                    });
                }
                let mut output = vec![0u8; abi::PF_OUT_DATA_SIZE];
                self.engine.read(self.output, &mut output)?;
                let global_data = read_u64(&output, abi::OUT_GLOBAL_DATA_OFFSET);
                let mut input = vec![0u8; abi::PF_IN_DATA_SIZE];
                self.engine.read(self.input, &mut input)?;
                write_u64(&mut input, abi::IN_GLOBAL_DATA_OFFSET, global_data);
                self.engine.write(self.input, &input)?;
                CMD_PARAMS_SETUP
            }
            _ => {
                return Err(ClassicError::Input(
                    "trace selector must be GLOBAL_SETUP or PARAMS_SETUP".into(),
                ));
            }
        };
        let before = self.trace_state_snapshot()?;
        self.engine
            .begin_execution_trace(selector_name, self.entry)?;
        let selector_label = match selector {
            CMD_GLOBAL_SETUP => "GLOBAL_SETUP",
            CMD_PARAMS_SETUP => "PARAMS_SETUP",
            _ => unreachable!("validated setup trace selector"),
        };
        let return_value = match self.invoke(selector) {
            Ok(return_value) => return_value,
            Err(source) => {
                self.engine.discard_execution_trace()?;
                return Err(selector_guest_error(selector_label, source));
            }
        };
        let after = match self.trace_state_snapshot() {
            Ok(after) => after,
            Err(error) => {
                self.engine.discard_execution_trace()?;
                return Err(error.into());
            }
        };
        let mut trace = self
            .engine
            .finish_execution_trace(return_value)
            .map_err(ClassicError::from)?;
        trace.set_state_changes(diff_trace_state(before, after));
        Ok(trace)
    }

    pub(super) fn configure_trace(
        &mut self,
        watches: Vec<TraceWatchSpec>,
        output_pixel: Option<[u32; 2]>,
    ) {
        self.engine
            .configure_trace_checkpoint_only(!watches.is_empty());
        self.engine.configure_trace_watches(watches);
        self.trace_output_pixel = output_pixel;
    }

    pub(super) fn call_with_optional_trace(
        &mut self,
        selector_name: &'static str,
        args: [u64; 6],
        trace_enabled: bool,
    ) -> Result<(u64, Option<ExecutionTrace>), ClassicError> {
        // F49's resident watch capability, with caller-supplied RVA rather
        // than a plugin-specific address. Unset means no tracing work.
        let trace_path =
            std::env::var_os("AEXCOMPAT_SMART_TRACE").filter(|_| selector_name == "SMART_RENDER");
        let resident_path = std::env::var_os("AEXCOMPAT_RESIDENT_TRACE")
            .filter(|_| selector_name == "SMART_RENDER");
        if resident_path.is_some() && trace_path.is_some() {
            return Err(ClassicError::Input(
                "Select either RESIDENT_TRACE or SMART_TRACE".into(),
            ));
        }
        if resident_path.is_some() {
            let path = std::env::var_os("AEXCOMPAT_RESIDENT_WATCHES").ok_or_else(|| {
                ClassicError::Input("RESIDENT_WATCHES requires a JSON file".into())
            })?;
            let file = std::fs::File::open(path)
                .map_err(|e| ClassicError::Input(format!("Resident watches: {e}")))?;
            self.configure_trace(resident_trace_watches(file)?, None);
        }
        let trace_enabled = trace_enabled || trace_path.is_some() || resident_path.is_some();
        if trace_path.is_some() {
            let config = std::env::var("AEXCOMPAT_SMART_TRACE_WATCH").map_err(|_| {
                ClassicError::Input("SMART_TRACE_WATCH requires rva,bytes,first|all".into())
            })?;
            self.configure_trace(smart_trace_watches(&config)?, None);
        }
        let before = trace_enabled
            .then(|| self.trace_state_snapshot())
            .transpose()?;
        if trace_enabled {
            self.engine
                .begin_execution_trace(selector_name, self.entry)?;
        }
        let return_value = match self.engine.call_selector_win64(self.entry, args) {
            Ok(return_value) => return_value,
            Err(source) => {
                if trace_enabled {
                    self.engine.discard_execution_trace()?;
                }
                return Err(selector_guest_error(selector_name, source));
            }
        };
        let after = trace_enabled
            .then(|| self.trace_state_snapshot())
            .transpose()?;
        let trace = if trace_enabled {
            let mut trace = self.engine.finish_execution_trace(return_value)?;
            trace.set_state_changes(diff_trace_state(
                before.expect("trace snapshot"),
                after.expect("trace snapshot"),
            ));
            Some(trace)
        } else {
            None
        };
        if let Some(path) = &resident_path {
            if let Some(trace) = &trace {
                write_resident_raw(std::path::Path::new(path), trace)?;
            }
        }
        if let Some(path) = trace_path.or(resident_path) {
            let file = std::fs::File::create(path)
                .map_err(|e| ClassicError::Input(format!("Smart trace file: {e}")))?;
            serde_json::to_writer(file, &trace)
                .map_err(|e| ClassicError::Input(format!("Smart trace serialization: {e}")))?;
        }
        Ok((return_value, trace))
    }

    pub(super) fn trace_state_snapshot(&mut self) -> Result<BTreeMap<String, String>, GuestError> {
        let mut input = vec![0u8; abi::PF_IN_DATA_SIZE];
        let mut output = vec![0u8; abi::PF_OUT_DATA_SIZE];
        self.engine.read(self.input, &mut input)?;
        self.engine.read(self.output, &mut output)?;
        Ok(BTreeMap::from([
            (
                "input.global_data".into(),
                format!("{:#x}", read_u64(&input, abi::IN_GLOBAL_DATA_OFFSET)),
            ),
            (
                "input.sequence_data".into(),
                format!("{:#x}", read_u64(&input, abi::IN_SEQUENCE_DATA_OFFSET)),
            ),
            (
                "input.frame_data".into(),
                format!("{:#x}", read_u64(&input, abi::IN_FRAME_DATA_OFFSET)),
            ),
            (
                "output.global_data".into(),
                format!("{:#x}", read_u64(&output, abi::OUT_GLOBAL_DATA_OFFSET)),
            ),
            (
                "output.sequence_data".into(),
                format!("{:#x}", read_u64(&output, abi::OUT_SEQUENCE_DATA_OFFSET)),
            ),
            (
                "output.frame_data".into(),
                format!("{:#x}", read_u64(&output, abi::OUT_FRAME_DATA_OFFSET)),
            ),
            (
                "output.num_params".into(),
                read_i32(&output, abi::OUT_NUM_PARAMS_OFFSET).to_string(),
            ),
            (
                "output.out_flags".into(),
                format!("{:#x}", read_u32(&output, abi::OUT_OUT_FLAGS_OFFSET)),
            ),
            (
                "output.out_flags2".into(),
                format!("{:#x}", read_u32(&output, abi::OUT_OUT_FLAGS2_OFFSET)),
            ),
            (
                "host.captured_parameters".into(),
                self.engine.parameters().len().to_string(),
            ),
        ]))
    }
}

pub(super) fn diff_trace_state(
    before: BTreeMap<String, String>,
    after: BTreeMap<String, String>,
) -> Vec<TraceStateValue> {
    before
        .into_iter()
        .filter_map(|(name, before)| {
            let after = after.get(&name)?.clone();
            (before != after).then_some(TraceStateValue {
                name,
                before,
                after,
            })
        })
        .collect()
}

pub(super) fn cleanup_error_code(result: Result<i32, ClassicError>) -> i32 {
    result.unwrap_or(CLEANUP_GUEST_ERROR)
}

pub(super) fn selector_failure(selector: &'static str, error: i32) -> Option<ClassicError> {
    (error != 0).then_some(ClassicError::Selector { selector, error })
}

pub(super) fn apply_runtime_end_failure<T>(
    result: &mut Result<T, LifecycleFailure<ClassicError>>,
    backend_kind: GpuRuntimeBackendKind,
    source: GuestError,
) {
    if result.is_ok() {
        *result = Err(LifecycleFailure::Dispatch {
            selector: match backend_kind {
                GpuRuntimeBackendKind::AppleOpenCl => "OPENCL_RUNTIME_END",
                GpuRuntimeBackendKind::WgpuMetal => "WGPU_METAL_RUNTIME_END",
            },
            source: ClassicError::Guest(source),
        });
    }
}

pub(super) fn selector_guest_error(selector: &'static str, source: GuestError) -> ClassicError {
    match source {
        GuestError::SelectorAbort { error, .. } => ClassicError::Selector { selector, error },
        source => ClassicError::SelectorGuest { selector, source },
    }
}

pub(super) fn bounded_failure_text(value: &str) -> String {
    bounded_text(value, MAX_FAILURE_TEXT_BYTES)
}

pub(super) fn bounded_crash_snapshot(snapshot: serde_json::Value) -> serde_json::Value {
    if serde_json::to_vec(&snapshot)
        .is_ok_and(|bytes| bytes.len() <= MAX_FAILURE_CRASH_SNAPSHOT_BYTES)
    {
        return snapshot;
    }

    let scalar = |name: &str| {
        snapshot
            .get(name)
            .cloned()
            .unwrap_or(serde_json::Value::Null)
    };
    serde_json::json!({
        "truncated": true,
        "reason": bounded_failure_text(snapshot.get("reason").and_then(|value| value.as_str()).unwrap_or("")),
        "registers": scalar("registers"),
        "instruction_address": scalar("instruction_address"),
        "instruction_rva": scalar("instruction_rva"),
        "instruction_bytes": bounded_text(snapshot.get("instruction_bytes").and_then(|value| value.as_str()).unwrap_or(""), 256),
        "runtime_target": scalar("runtime_target"),
        "live_handle_count": scalar("live_handle_count"),
        "next_pf_handle_data": scalar("next_pf_handle_data"),
        "pf_handle_data_end": scalar("pf_handle_data_end"),
        "handle_allocation_count": snapshot.get("handle_allocations").and_then(|value| value.as_array()).map_or(0, Vec::len),
        "handle_allocation_failure_count": snapshot.get("handle_allocation_failures").and_then(|value| value.as_array()).map_or(0, Vec::len),
    })
}

pub(super) fn decode_return_message(bytes: &[u8]) -> Option<String> {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    (end != 0).then(|| String::from_utf8_lossy(&bytes[..end]).into_owned())
}

pub(super) fn bounded_text(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_owned();
    }
    let mut end = max_bytes;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}

// Resident Smart input/output pointer watches. The caller owns the RVA and path.
pub(super) fn smart_trace_watches(config: &str) -> Result<Vec<TraceWatchSpec>, ClassicError> {
    let invalid = || {
        ClassicError::Input(
            "SMART_TRACE_WATCH requires hex-rva,bytes,first|all (1..=1048576 bytes)".into(),
        )
    };
    let fields: Vec<_> = config.split(',').collect();
    if fields.len() != 3 {
        return Err(invalid());
    }
    let rva = u64::from_str_radix(fields[0].trim_start_matches("0x"), 16).map_err(|_| invalid())?;
    let size: usize = fields[1].parse().map_err(|_| invalid())?;
    if size == 0 || size > 1048576 {
        return Err(invalid());
    }
    let occurrence = match fields[2] {
        "first" => Some(1),
        "all" => None,
        _ => return Err(invalid()),
    };
    Ok([("input", "rcx"), ("output", "rdx")]
        .into_iter()
        .map(|(id, register)| TraceWatchSpec {
            id: id.into(),
            function_rva: Some(rva),
            instruction_rva: None,
            absolute_address: None,
            register,
            dereference_offset: None,
            dereference_offsets: Vec::new(),
            size,
            occurrence,
            image_coordinate: None,
            image_row_offset: None,
            image_format: None,
        })
        .collect())
}

/// C53b-compatible resident watch configuration. Offsets are successive pointer
/// reads, never slices. The captured entry pointer is reused on return.
pub(super) fn resident_trace_watches(
    reader: impl std::io::Read,
) -> Result<Vec<TraceWatchSpec>, ClassicError> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Watch {
        id: String,
        function_rva: Option<u64>,
        instruction_rva: Option<u64>,
        register: String,
        dereference_offset: Option<u64>,
        #[serde(default)]
        dereference_offsets: Vec<u64>,
        size: usize,
        occurrence: Option<u64>,
    }
    let invalid = || {
        ClassicError::Input("Resident watches require 1..64 unique nonempty IDs, exactly one RVA, a supported register, 1..268435456 bytes, positive occurrence and at most 16 pointer offsets (singular or plural)".into())
    };
    let specs: Vec<Watch> = serde_json::from_reader(reader)
        .map_err(|e| ClassicError::Input(format!("Resident watch JSON: {e}")))?;
    if specs.is_empty() || specs.len() > 64 {
        return Err(invalid());
    }
    let mut ids = std::collections::HashSet::new();
    specs
        .into_iter()
        .map(|w| {
            if w.id.is_empty()
                || !ids.insert(w.id.clone())
                || w.function_rva.is_some() == w.instruction_rva.is_some()
                || !(1..=268435456).contains(&w.size)
                || w.occurrence == Some(0)
                || w.dereference_offsets.len() > 16
                || (w.dereference_offset.is_some() && !w.dereference_offsets.is_empty())
            {
                return Err(invalid());
            }
            let register = match w.register.as_str() {
                "rcx" => "rcx",
                "rdx" => "rdx",
                "r8" => "r8",
                "r9" => "r9",
                "rax" => "rax",
                "stack5" => "stack5",
                "stack6" => "stack6",
                "stack7" => "stack7",
                "stack8" => "stack8",
                _ => return Err(invalid()),
            };
            Ok(TraceWatchSpec {
                id: w.id,
                function_rva: w.function_rva,
                instruction_rva: w.instruction_rva,
                absolute_address: None,
                register,
                dereference_offset: w.dereference_offset,
                dereference_offsets: w.dereference_offsets,
                size: w.size,
                occurrence: w.occurrence,
                image_coordinate: None,
                image_row_offset: None,
                image_format: None,
            })
        })
        .collect()
}

/// Numeric witness indices avoid interpreting user watch IDs as paths. Decode
/// in bounded chunks so raw export does not allocate another full plane.
pub(super) fn write_resident_raw(
    path: &std::path::Path,
    trace: &ExecutionTrace,
) -> Result<(), ClassicError> {
    use std::io::Write;
    for (index, witness) in trace.memory_witnesses.iter().enumerate() {
        for (when, snapshot) in [("before", &witness.before), ("after", &witness.after)] {
            if let Some(hex) = &snapshot.hex {
                let mut name = path.as_os_str().to_os_string();
                name.push(format!(".{index:03}.{when}.bin"));
                let mut file = std::io::BufWriter::new(
                    std::fs::File::create(name)
                        .map_err(|e| ClassicError::Input(format!("Resident raw file: {e}")))?,
                );
                for chunk in hex.as_bytes().chunks(8192) {
                    let bytes = chunk
                        .chunks_exact(2)
                        .map(|pair| {
                            let nibble = |c: u8| if c <= b'9' { c - b'0' } else { c - b'a' + 10 };
                            (nibble(pair[0]) << 4) | nibble(pair[1])
                        })
                        .collect::<Vec<_>>();
                    file.write_all(&bytes)
                        .map_err(|e| ClassicError::Input(format!("Resident raw write: {e}")))?;
                }
                file.flush()
                    .map_err(|e| ClassicError::Input(format!("Resident raw flush: {e}")))?;
            }
        }
    }
    Ok(())
}
