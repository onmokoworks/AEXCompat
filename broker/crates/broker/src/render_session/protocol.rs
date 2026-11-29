//! Session requests, outcomes, and bounded control-message types.

use crate::image_render::{
    GpuRuntimePolicyInput, InteractiveParameter, MAX_DIMENSION, ParameterAnimation,
    RenderGpuBackend, RenderPixelFormat,
};
use crate::secure_image_dispatch::ApprovedImageArtifact;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Base version of the control-message envelope (`frame_done`/`render_frame`
/// `v`). Kept at 1; the per-frame-attributes messages use v2
/// (`kRenderFrameParametersVersion`).
pub(super) const PROTOCOL_VERSION: u32 = 1;
pub(super) const MAX_MESSAGE_BYTES: usize = crate::parameter_limits::MAX_PARAMETER_MESSAGE_BYTES;
/// A discovery session's `inspect_done` carries the full parameter report, so
/// its reader allows 4 MiB frames (design §4); every other session flavor
/// uses the separately bounded parameter-message budget.
pub(super) const MAX_DISCOVERY_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
pub const EXIT_PROTOCOL_VIOLATION: u32 = 23;
pub const EXIT_INVARIANT_FAILURE: u32 = 24;

pub(super) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// Maps the session flavor to the worker command word (protocol §3, v1.1).
/// SmartFX ARGB32f carries the GPU backend in the command word, mirroring the
/// deleted one-shot `--smart-image32[-cpu|-opencl|-directx]` family; every other
/// depth is CPU-only, and classic sessions reject explicit GPU backends.
pub(super) fn session_command(
    pixel_format: RenderPixelFormat,
    smart: bool,
    gpu_backend: RenderGpuBackend,
) -> io::Result<&'static str> {
    if !smart {
        return match gpu_backend {
            RenderGpuBackend::Auto | RenderGpuBackend::Cpu => Ok(match pixel_format {
                RenderPixelFormat::Argb8 => "--render-session-v1",
                RenderPixelFormat::Argb16 => "--render-session16-v1",
                RenderPixelFormat::Argb32f => "--render-session32-v1",
            }),
            _ => Err(invalid("GPU backends require a SmartFX ARGB32f session")),
        };
    }
    match (pixel_format, gpu_backend) {
        (RenderPixelFormat::Argb32f, RenderGpuBackend::Auto | RenderGpuBackend::Cuda) => {
            Ok("--smart-session32-v1")
        }
        (RenderPixelFormat::Argb32f, RenderGpuBackend::OpenCl) => Ok("--smart-session32-opencl-v1"),
        (RenderPixelFormat::Argb32f, RenderGpuBackend::DirectX) => {
            Ok("--smart-session32-directx-v1")
        }
        (RenderPixelFormat::Argb32f, RenderGpuBackend::Cpu) => Ok("--smart-session32-cpu-v1"),
        (RenderPixelFormat::Argb8, RenderGpuBackend::Auto | RenderGpuBackend::Cpu) => {
            Ok("--smart-session-v1")
        }
        (RenderPixelFormat::Argb16, RenderGpuBackend::Auto | RenderGpuBackend::Cpu) => {
            Ok("--smart-session16-v1")
        }
        _ => Err(invalid(
            "an explicit GPU backend requires a SmartFX ARGB32f session",
        )),
    }
}

/// Host-controlled world transformations for a metamorphic diagnostic run.
/// This is never inferred from the plug-in identity and is absent on ordinary
/// renders. The worker revalidates the same bounds before creating any world.
#[derive(Clone, Copy, Debug, Default)]
pub struct DiagnosticWorldLayout {
    pub input_row_padding: u32,
    pub input_padding_byte: Option<u8>,
    pub input_pixel_format: Option<RenderPixelFormat>,
    pub output_row_padding: u32,
    pub input_origin_x: i32,
    pub input_origin_y: i32,
    pub request_rect: Option<[i32; 4]>,
    pub extent_hint: Option<[i32; 4]>,
}

impl DiagnosticWorldLayout {
    pub(super) fn encoded(
        self,
        width: u32,
        height: u32,
        format: RenderPixelFormat,
        smart: bool,
    ) -> io::Result<String> {
        let input_bytes =
            u32::try_from(self.input_pixel_format.unwrap_or(format).bytes_per_pixel()).unwrap();
        let output_bytes = u32::try_from(format.bytes_per_pixel()).unwrap();
        let valid_rect = |rect: [i32; 4]| {
            rect[0] >= 0
                && rect[1] >= 0
                && rect[2] > rect[0]
                && rect[3] > rect[1]
                && i64::from(rect[2]) <= i64::from(width)
                && i64::from(rect[3]) <= i64::from(height)
        };
        if self.input_row_padding > 256
            || self.output_row_padding > 256
            || self.input_row_padding % input_bytes != 0
            || self.output_row_padding % output_bytes != 0
            || self.input_origin_x.unsigned_abs() > MAX_DIMENSION
            || self.input_origin_y.unsigned_abs() > MAX_DIMENSION
            || self
                .request_rect
                .is_some_and(|rect| !smart || !valid_rect(rect))
            || self.extent_hint.is_some_and(|rect| !valid_rect(rect))
        {
            return Err(invalid("render diagnostic world layout is invalid"));
        }
        let request = self.request_rect.unwrap_or([-1; 4]);
        let extent = self.extent_hint.unwrap_or([-1; 4]);
        let legacy = format!(
            "v1|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.input_row_padding,
            self.output_row_padding,
            self.input_origin_x,
            self.input_origin_y,
            request[0],
            request[1],
            request[2],
            request[3],
            extent[0],
            extent[1],
            extent[2],
            extent[3]
        );
        Ok(match (self.input_padding_byte, self.input_pixel_format) {
            (fill, Some(input_format)) => format!(
                "v3|{}|{}|{}",
                &legacy[3..],
                fill.unwrap_or(0x5a),
                input_format.bytes_per_pixel()
            ),
            (Some(fill), None) => format!("v2|{}|{fill}", &legacy[3..]),
            (None, None) => legacy,
        })
    }
}

pub struct SessionOpenRequest<'a> {
    pub repository: &'a Path,
    pub plugin_path: &'a Path,
    pub plugin_sha256: &'a str,
    pub parameters: Option<&'a [InteractiveParameter]>,
    /// A pre-encoded worker payload used verbatim instead of encoding
    /// `parameters`. The fixture-manifest route (`render_scattermap_fixture`)
    /// builds its payload from a descriptor profile via `encode_worker_payload`, which the
    /// `InteractiveParameter` list cannot represent; before #365 that route was
    /// the reason a one-shot argv transport had to exist at all. Both encoders
    /// emit the same `v2|`/`v3|` grammar the worker decodes, so the session
    /// carries either one in the same argv slot. `None` encodes `parameters`.
    pub payload_override: Option<&'a str>,
    /// Parameter animation timeline evaluated by the worker at each frame's
    /// current_time (issue #132). Bindings are validated against `parameters`
    /// before launch, exactly like the one-shot entry.
    pub parameter_animation: Option<&'a [ParameterAnimation]>,
    /// External aux channel manifest (`--aux-manifest-v1`), strictly parsed
    /// by the worker; must be an absolute path to an existing file.
    pub aux_manifest: Option<&'a Path>,
    /// World snapshot dump directory (`--dump-worlds-v1`); must be an
    /// absolute path to an existing directory.
    pub world_dump_dir: Option<&'a Path>,
    /// Enables the worker's per-output checksum detail records
    /// (`--output-checksum-detail-v1`).
    pub output_checksum_detail: bool,
    /// Static mask context trailer (`v2|`), already encoded by
    /// `encode_mask_context`; carried in the session launch argv (issue #98
    /// W1-3b). Precedes the spatial trailer in the one-shot positional order.
    pub mask_trailer: Option<String>,
    /// Static spatial context trailer (`spatial:v*`), already encoded by
    /// `encode_spatial_context`; carried in the session launch argv so the
    /// hoisted SEQUENCE_SETUP and every frame observe it (issue #98 W1-3).
    pub spatial_trailer: Option<String>,
    /// Validated single authored camera snapshot, parsed before plug-in dispatch.
    pub camera_trailer: Option<String>,
    /// Static render-environment trailer (`render:v1|`, or `render:v2|` with
    /// an explicit SmartFX output request), already encoded by
    /// `encode_render_environment`.
    pub render_environment_trailer: Option<String>,
    /// Static audio-source trailer (`session-audio:v1|<samples>|<rate>|<path>`),
    /// carrying the same span the one-shot passes as three bare argv slots under
    /// deleted `--render-image-audio` (issue #339). The plug-in sees one source for the
    /// whole session, so it rides the launch argv rather than the frame message.
    /// Rides at the tail of the *positional* section, behind the other optional
    /// trailers, so the worker peels it first of those. The auxiliary option
    /// pairs are appended after it and are stripped before any of this.
    pub audio_trailer: Option<String>,
    /// Alpha-as-coverage parameter slots (`--alpha-as-coverage-v1`), issue #98
    /// W1-4c. The worker publishes the alpha-coverage provider once at launch
    /// (a global the classic render runtime reads on every frame), matching the
    /// session's set-once lifetime, so only the slot list travels. Empty means
    /// the option is not emitted.
    pub alpha_as_coverage_params: &'a [u32],
    /// Conformance render-settings trailer (`--conformance-render-settings-v1`),
    /// already validated by the wrapper. The broker pre-transforms the input for
    /// the requested alpha mode on both routes; forwarding the trailer makes the
    /// session worker report the same `render_settings` block the one-shot path
    /// reports (it only feeds the worker's report, not the render). `None` leaves
    /// the option unset (the worker reports the legacy null settings) (#275).
    pub conformance_render_settings: Option<&'a str>,
    /// Secondary layers, static for the whole session (issue #98 W1-4). The
    /// pixels travel as inherited per-layer file HANDLEs, not section slots
    /// (#268): open streams each layer to its own file under
    /// target/image-transport, passes the read handle through the inherited
    /// handle list, and rides the slot/geometry plus the handle value on the
    /// `session-layers:v2|` launch trailer.
    pub layers: &'a [SessionLayer],
    pub dependencies: Vec<ApprovedImageArtifact>,
    /// Discovery-confirmed AEGP providers initialized in this worker before
    /// the PF module. Their broker-owned manifest stays alive with the
    /// resident session and declares the exact suites each provider exposed.
    pub companions: Vec<crate::companion_manifest::ApprovedCompanion>,
    /// In-place load mode (issue #751): non-empty opens the session on the
    /// plug-in's real path with these directories admitted into the worker's
    /// DLL search set, instead of staging a sealed tree. Mutually exclusive
    /// with `dependencies`. GPU sessions carry their AEXRMA1 authorization
    /// through the broker-owned image transport (#815). Cluster sessions
    /// combine with it since step 3 (#812): they ride cluster-manifest-v2.
    pub dependency_search_dirs: Vec<PathBuf>,
    pub width: u32,
    pub height: u32,
    pub pixel_format: RenderPixelFormat,
    pub time_step: i32,
    pub total_time: i32,
    pub time_scale: u32,
    /// Per-frame watchdog deadline; the job is terminated when a frame's
    /// response does not arrive in time (protocol §7).
    pub frame_deadline: Duration,
    /// Selects the SmartFX resident session (protocol v1.1): the smart worker
    /// runs PreRender→SmartRender per frame under the hoisted sequence.
    pub smart: bool,
    /// GPU backend for smart ARGB32f sessions, carried in the command word
    /// like the one-shot smart dispatch. `Auto` without a runtime policy
    /// degrades to the CPU command (a session cannot retry mid-flight, so the
    /// one-shot's preflight fallback happens at open instead); an explicit
    /// GPU backend without a policy fails closed.
    pub gpu_backend: RenderGpuBackend,
    /// Session-bound authenticated runtime module policy inputs, required for
    /// every GPU-backed launch, exactly like the one-shot GPU path. A policy is
    /// inert, but accepted, for classic/CPU sessions that never attempt GPU.
    pub gpu_runtime_policy: Option<GpuRuntimePolicyInput<'a>>,
    /// Per-launch environment inputs (issue #910): extra child environment
    /// variables and the opt-in minidump directory, carried explicitly so a
    /// caller never has to set them on the broker process (which every
    /// concurrent session would then see).
    pub launch_environment: crate::secure_launch::LaunchEnvironment,
}

/// Stable identity of one effect registered by a PluginData bundle (#1260).
/// Both fields are required: the index makes selection unambiguous within the
/// bounded registration order, while the exact match-name bytes prevent a
/// changed/reordered bundle from silently dispatching another effect.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PluginDataEffectSelector {
    pub index: u32,
    pub match_name_hex: String,
}

impl PluginDataEffectSelector {
    pub(crate) fn encoded(&self) -> io::Result<String> {
        if self.index >= 64
            || self.match_name_hex.is_empty()
            || self.match_name_hex.len() > 512
            || !self.match_name_hex.len().is_multiple_of(2)
            || !self
                .match_name_hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(invalid("PluginData effect selector is invalid"));
        }
        for pair in self.match_name_hex.as_bytes().chunks_exact(2) {
            let value = u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
            if value < 0x20 || value == 0x7f {
                return Err(invalid("PluginData effect selector contains unsafe bytes"));
            }
        }
        Ok(format!("v1|{}|{}", self.index, self.match_name_hex))
    }
}

pub(super) fn append_plugin_data_selector_args(
    args: &mut Vec<String>,
    selector: Option<&PluginDataEffectSelector>,
) -> io::Result<()> {
    if let Some(selector) = selector {
        args.extend(["--plugin-data-selector-v1".to_owned(), selector.encoded()?]);
    }
    Ok(())
}

/// A secondary layer whose RGBA8 pixels travel as an inherited per-layer file
/// HANDLE for the whole session (#268), read once by the worker at open.
/// Width/height are the layer's own geometry, independent of the primary input.
/// A timed layer (issue #98 W1-4b) additionally carries the frame time at which
/// the worker admits it; the worker selects the matching timed entry per frame
/// with the same rational-time test the one-shot path uses.
/// Slot zero explicitly authors an immutable, time-invariant primary source
/// for Smart sessions: same dimensions and pixels as every submitted frame,
/// not timed/dynamic, no custom layer layouts or cluster swaps. Ordinary
/// streamed sessions omit slot zero and retain missing-time failures.
#[derive(Clone)]
pub struct SessionLayer {
    pub slot: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// `Some((time, time_scale))` marks this a timed layer; `None` is a static
    /// secondary that renders on every frame.
    pub timed: Option<(i32, u32)>,
    /// The caller intends to replace these pixels between frames through
    /// [`super::RenderSession::update_dynamic_layer`] (issue #674: AviUtl2's virtual
    /// buffer driving an animated displacement map). The worker then keeps the
    /// layer's file handle open and re-reads it before every frame instead of
    /// consuming it at open. Geometry stays fixed at open either way, so only
    /// the bytes may change. Not combinable with `timed`, which already means
    /// "this layer belongs to one point in time".
    pub dynamic: bool,
}

/// A per-layer world shape carried beside (not inside) the inherited RGBA8
/// HANDLE transport. Ordinary sessions omit this and retain the v2 trailer.
#[derive(Clone, Debug)]
pub struct SessionLayerLayout {
    pub slot: u32,
    pub pixel_format: RenderPixelFormat,
    pub row_padding: u32,
    pub padding_byte: u8,
    pub origin_x: i32,
    pub origin_y: i32,
    pub extent: [i32; 4],
}

pub struct SessionWorldCapture<'a> {
    pub stage: &'a str,
    pub file: &'a std::fs::File,
}

#[derive(Debug)]
pub enum FrameStatus {
    /// The frame rendered and every per-frame invariant held. `pixels` are
    /// the validated native RGBA bytes copied out of the output slot.
    Rendered {
        pixels: Vec<u8>,
        /// The frame's actual rendered dimensions. Equal to the session
        /// dimensions for a fixed-size effect, smaller for a shrink-output
        /// effect (#261); `pixels` is packed at exactly `width*height*bpp`.
        width: u32,
        height: u32,
        /// The frame's top-left relative to the layer origin. Negative when an
        /// effect grew its output past the layer (#914), and positive when a
        /// classic effect cropped: both render paths fill it now, the smart one
        /// from `result_rect`'s top-left and the classic one by negating
        /// `PF_OutData::origin` (#984). Zero when nothing resized, which is
        /// where the output already starts.
        origin_x: i32,
        origin_y: i32,
    },
    /// A frame-local compatibility diagnostic (selector error, time scale
    /// mismatch). The session stays usable; continuing is the caller's call.
    FrameError {
        render_error: i64,
        missing_dependency: Option<String>,
        /// What the plug-in itself wrote into `PF_OutData::return_msg` while
        /// failing. The SDK's own suite helper writes "Couldn't load suite."
        /// there, and plug-ins write their own reason, so this is often the
        /// whole diagnosis (issue #707). Absent when the plug-in said nothing.
        return_message: Option<FrameReturnMessage>,
        /// The frame failed because a selector raised an SEH exception, rather
        /// than because the plug-in returned `render_error` normally. This is
        /// essential when the worker's fail-closed substitute (512) collides
        /// with a real PF_Err value (issue #983). Present only with
        /// `render_error == 512`: the worker attaches it to the substitute it
        /// explains and to nothing else, and the session fails closed on any
        /// other shape. The fault named is the one whose substituted 512 is
        /// this `render_error`, not merely the last fault of the frame: a frame
        /// whose 512 was decided before its first fault (the plug-in's own 512
        /// from RENDER and then a FRAME_SETDOWN fault, say) carries none. The
        /// converse does not hold: a 512 without this field is a 512 that no
        /// SEH fault explains, not proof the plug-in returned it itself, since
        /// an escaped C++ exception, a failed module audit, and a guard
        /// refusal substitute the same number without a fault. The fault
        /// fingerprint (site, module, RVA, unwind) stays on the worker's
        /// `stage:selector_seh` stderr line (issue #1212); this is the
        /// bounded, frame-scoped discriminator.
        selector_crash: Option<SelectorCrash>,
    },
    /// The Smart selector returned success, but the guarded output retained
    /// its initialization sentinel. This typed host observation is not a
    /// plug-in-returned numeric -6.
    SmartOutputUntouched,
    // An expand-output effect that overruns the launch slot no longer surfaces to
    // the caller: `render_frame` grows the shared section in place and waits for
    // the worker's follow-up ok (protocol §3, issue #262), so it always resolves
    // to `Rendered` at the expanded dimensions. The re-open path (a distinct
    // `ResizeNeeded` outcome) is gone, and with it the SEQUENCE/FRAME setup and
    // setdown replay it caused.
}

#[derive(Debug)]
pub struct FrameOutcome {
    pub frame_index: u32,
    pub status: FrameStatus,
    pub depth_provenance: Option<FrameDepthProvenance>,
    pub performance: FramePerformance,
}

/// Advisory phase measurements for one frame. The broker-owned clock measures
/// transport and validation; the worker clock measures only its own phases.
/// Neither is used to change the frame verdict or deadline.
#[derive(Clone, Debug, Default, Serialize)]
pub struct FramePerformance {
    pub broker_frame_wall_ns: u64,
    pub broker_input_write_ns: u64,
    pub broker_output_verify_ns: Option<u64>,
    pub worker_setup_ns: Option<u64>,
    pub worker_render_ns: Option<u64>,
    pub render_selector_ns: Option<u64>,
    pub worker_finalize_ns: Option<u64>,
    pub worker_live_commit_bytes: Option<u64>,
    pub worker_peak_commit_bytes: Option<u64>,
    pub worker_job_peak_commit_bytes: Option<u64>,
    pub output_bytes: Option<u64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorkerFramePerformance {
    pub(super) worker_setup_ns: Option<u64>,
    pub(super) worker_render_ns: Option<u64>,
    pub(super) render_selector_ns: Option<u64>,
    pub(super) worker_finalize_ns: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FrameDepthProvenance {
    pub advertised_out_flags: u32,
    pub advertised_out_flags2: u32,
    pub advertised_depth_supported: bool,
    pub planned_dispatch_pixel_bytes: Option<u32>,
    pub dispatch_pixel_bytes: Option<u32>,
}

/// Why a session stopped accepting frames. Everything here is fail-closed:
/// the worker job is dead (or being killed) by the time the reason is stored.
#[derive(Clone)]
pub struct SessionInvalidation {
    pub reason: &'static str,
    pub detail: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FrameDoneOutput {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) rowbytes: u64,
    pub(super) pixel_format: String,
    /// How many bytes the worker packed into the slot. The broker derives the
    /// same extent from `width`/`height` and refuses a disagreement, which is
    /// the layout cross-check the per-frame SHA-256 used to carry (#690).
    pub(super) packed_bytes: u64,
    pub(super) guards_intact: bool,
    /// Where the frame sits relative to the layer origin. An effect that grows
    /// its output starts these pixels above and left of the layer's (0,0), so
    /// this is negative; a classic effect that crops starts them inside it, so
    /// this is positive. A caller placing the frame back into a fixed-size
    /// image needs it to know which part covers the layer (#914). SmartFX fills
    /// it from `result_rect`'s top-left; classic negates `PF_OutData::origin`
    /// on an accepted resize (#984). Absent (0) when nothing resized and on any
    /// worker that predates the field, which is where the output already
    /// starts.
    #[serde(default)]
    pub(super) origin_x: i32,
    #[serde(default)]
    pub(super) origin_y: i32,
    /// A SmartFX frame whose PreRender returned a legally empty result_rect
    /// (#278): width/height are 0 and there are no output pixels. Absent (false)
    /// for every normal frame, where a zero dimension stays an invariant
    /// failure. Only the worker's smart session frame loop sets it.
    #[serde(default)]
    pub(super) empty_result: bool,
    #[serde(default)]
    pub(super) advertised_out_flags: Option<u32>,
    #[serde(default)]
    pub(super) advertised_out_flags2: Option<u32>,
    #[serde(default)]
    pub(super) advertised_depth_supported: Option<bool>,
    #[serde(default)]
    pub(super) planned_dispatch_pixel_bytes: Option<u32>,
    #[serde(default)]
    pub(super) dispatch_pixel_bytes: Option<u32>,
}

/// A selector's own account of why it failed, as left in
/// `PF_OutData::return_msg` (issue #707). The worker only reports it for a
/// selector that also returned an error, and only when it is printable ASCII.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FrameReturnMessage {
    /// The selector that wrote it; the buffer is reused across selectors.
    pub selector: String,
    pub text: String,
    pub error: i64,
    /// The plug-in raised `PF_OutFlag_DISPLAY_ERROR_MESSAGE` alongside it, i.e.
    /// it meant this for the user rather than for a log.
    pub display_requested: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SelectorCrash {
    pub selector: String,
    pub exception_code: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FrameDone {
    pub(super) v: u32,
    #[serde(rename = "type")]
    pub(super) kind: String,
    pub(super) frame_index: u32,
    #[serde(default)]
    pub(super) case_cleanup: Option<bool>,
    #[serde(default)]
    pub(super) case_report: Option<Value>,
    #[serde(default)]
    pub(super) performance: Option<WorkerFramePerformance>,
    pub(super) status: String,
    #[serde(default)]
    pub(super) output: Option<FrameDoneOutput>,
    pub(super) render_error: i64,
    #[serde(default)]
    pub(super) smart_output_untouched: bool,
    #[serde(default)]
    pub(super) route_mismatch: Option<SmartRouteMismatch>,
    #[serde(default)]
    pub(super) missing_dependency: Option<String>,
    #[serde(default)]
    pub(super) return_message: Option<FrameReturnMessage>,
    #[serde(default)]
    pub(super) selector_crash: Option<SelectorCrash>,
    #[serde(default)]
    pub(super) generation: Option<u32>,
    /// Present only on a "resize_needed" status (#262): the dimensions the
    /// in-place grown output slot must accommodate.
    #[serde(default)]
    pub(super) width: Option<u32>,
    #[serde(default)]
    pub(super) height: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SmartRouteMismatch {
    pub(super) reason: String,
    pub(super) advertised_out_flags2: u32,
}

impl FrameDone {
    pub(super) fn malformed_route_mismatch(&self, smart: bool) -> bool {
        self.route_mismatch.as_ref().is_some_and(|mismatch| {
            !smart
                || self.status != "error"
                || self.render_error != -49
                || mismatch.reason != "smart_render_not_advertised"
                || mismatch.advertised_out_flags2 & (1 << 10) != 0
                || self.smart_output_untouched
                || self.missing_dependency.is_some()
                || self.return_message.is_some()
                || self.selector_crash.is_some()
        })
    }
}

/// Frame-wait events (protocol §7's three-way wait): a control message from
/// the reader thread, or the process-death watcher firing. The deadline is
/// the receive timeout itself.
pub(super) enum SessionEvent {
    Message(Vec<u8>),
    /// The reader rejected the response framing (zero/oversized length or a
    /// truncated body). Explicit because the watcher keeps the channel open,
    /// so a disconnect can no longer signal this.
    ReaderViolation,
    ProcessExited,
}

/// How long a frame wait keeps draining after the process-death watcher
/// fires, so a frame_done the worker wrote just before dying (already in the
/// pipe buffer) is still honored instead of racing the watcher.
pub(super) const PROCESS_EXIT_DRAIN: Duration = Duration::from_millis(500);

pub(super) enum FrameWait {
    Message(Vec<u8>),
    Deadline,
    WorkerGone,
    FramingViolation,
}
