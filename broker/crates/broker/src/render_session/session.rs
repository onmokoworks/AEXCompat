//! Resident worker launch, session ownership, and close lifecycle.

use super::cluster::{ClusterRenderPlugins, ClusterSessionState};
use super::protocol::{
    DiagnosticWorldLayout, FrameWait, MAX_MESSAGE_BYTES, PROCESS_EXIT_DRAIN,
    PluginDataEffectSelector, SessionEvent, SessionInvalidation, SessionLayerLayout,
    SessionOpenRequest, SessionWorldCapture, append_plugin_data_selector_args, invalid,
    session_command,
};
use super::shared_memory::{
    DEPTH_CODE_OFFSET, FRAME_HEIGHT_OFFSET, FRAME_WIDTH_OFFSET, HEADER_MAGIC,
    INPUT_GENERATION_OFFSET, LAYER_SLOT_COUNT_OFFSET, MAGIC_OFFSET, MAX_HEIGHT_OFFSET,
    MAX_WIDTH_OFFSET, OUTPUT_GENERATION_OFFSET, SECTION_HARD_CAP_BYTES, SessionGeometry,
    SessionTransport, VERSION_OFFSET, depth_code,
};
use super::transport::{OwnedHandle, inheritable_pipe, inheritable_security, read_exact_handle};
use super::validate_final_report;
use crate::image_render::{
    INTERACTIVE_RENDER_TIMEOUT_MS, MAX_DIMENSION, MAX_PIXELS, RenderGpuBackend, RenderPixelFormat,
    decode_sha256_hex, encode_default_interactive_payload, isolated_worker_diagnostics,
    parameter_animation_sidecar_json, propagate_bee_facade, runtime_backend,
    validate_animation_bindings,
};
use crate::runtime_module_policy::{WorkerModuleValidation, authenticate_gpu_worker_report};
use crate::secure_image_dispatch::{
    ApprovedImageArtifact, GpuRuntimeAuthorization, SecureImageDispatch, WorkerKind,
    dispatch_secure_gpu_image_session, dispatch_secure_image_session,
};
use crate::secure_launch::{SecureLaunchResult, SecureSessionProcess};
use crate::windows_process::{SessionChildHandles, WorkerDesktopPolicy};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::ptr::null;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation,
};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MapViewOfFile, PAGE_READWRITE,
};

pub(super) const CLOSE_COLLECT_TIMEOUT: Duration =
    Duration::from_millis(INTERACTIVE_RENDER_TIMEOUT_MS);

/// How long a close-handshake write failure waits for the process object to
/// catch up with the pipe. Windows closes a dying process's handles before it
/// signals the process itself, so a worker that exits on its own leaves a
/// window where the write already fails while `has_exited` still reports it
/// running. Only a worker that is genuinely alive and unreachable pays this.
const EXIT_SETTLE_TIMEOUT: Duration = Duration::from_secs(2);

/// Waits up to [`EXIT_SETTLE_TIMEOUT`] for `process` to report its exit.
pub(crate) fn settled_as_exited(process: Option<&SecureSessionProcess>) -> bool {
    let Some(process) = process else {
        return false;
    };
    let deadline = Instant::now() + EXIT_SETTLE_TIMEOUT;
    loop {
        if process.has_exited() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// After a broker-initiated job termination the process is already gone;
/// collection just drains readers and accounting.
pub(super) const POST_TERMINATION_COLLECT_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) struct CollectedExit {
    pub(super) result: Option<SecureLaunchResult>,
    pub(super) error: Option<String>,
}

pub struct RenderSession {
    pub(super) process: Option<SecureSessionProcess>,
    pub(super) collected: Option<CollectedExit>,
    pub(super) transport: SessionTransport,
    pub(super) receiver: mpsc::Receiver<SessionEvent>,
    pub(super) process_exit_observed: bool,
    pub(super) geometry: SessionGeometry,
    pub(super) time_scale: u32,
    pub(super) total_time: i32,
    pub(super) frame_deadline: Duration,
    pub(super) invalidation: Option<SessionInvalidation>,
    pub(super) independent_cases: bool,
    pub(super) last_case_report: Option<Value>,
    pub(super) response_limit: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    pub(super) last_output_generation: u32,
    pub(super) frames_ok: u32,
    pub(super) frames_errored: u32,
    pub(super) memory_monitor: crate::memory_diagnostics::MemoryMonitor,
    pub(super) smart_output_untouched_frames: u32,
    pub(super) parameter_update_frames: u32,
    pub(super) opened: Instant,
    pub(super) plugin_sha256: String,
    /// SmartFX session (protocol v1.1); selects the smart worker's final
    /// report contract when validating a clean close.
    pub(super) smart: bool,
    /// Cluster session state (issue #405): present when the session was
    /// opened with `open_cluster` and may swap plugins within the launch
    /// manifest.
    pub(super) cluster: Option<ClusterSessionState>,
    /// Keeps the in-place cluster manifest transport (issue #751) alive for
    /// the whole session; the worker read it at launch, and the drop removes
    /// the document from target/image-transport.
    _in_place_transport: Option<crate::cluster_manifest::ClusterManifestTransport>,
    /// Keeps `--companion-manifest-v1` alive for the resident worker lifetime.
    _companion_transport: Option<crate::companion_manifest::CompanionManifestTransport>,
    /// Keeps the AEXRMA1 document alive for the whole GPU session. Staged
    /// launches copy it into the sealed tree; in-place launches read this
    /// broker-owned absolute transport path before loading plug-in code.
    _runtime_authorization:
        Option<crate::runtime_module_authorization::RuntimeAuthorizationTransport>,
    /// Keeps the animation sidecar alive for the whole session; the worker
    /// reads it once at launch, but leaving transport files behind on drop
    /// would leak into target/image-transport.
    _animation_sidecar: Option<AnimationSidecar>,
    /// Keeps the per-layer transport files (#268) alive for the whole session
    /// and removes them on drop; the worker reads each layer once at open via
    /// its inherited handle.
    _layer_sidecars: LayerSidecars,
    /// Writable handles for the layers the caller declared `dynamic` (issue
    /// #674), keyed by slot with the byte length fixed at open. The worker
    /// holds its own read handle to the same file and re-reads it before each
    /// frame, so replacing the bytes here is what animates the map.
    dynamic_layers: Vec<DynamicLayer>,
    // An explicitly authored still primary is immutable for this session.
    // This guards source semantics, not plug-in identity or launch permission.
    pub(super) still_primary_sha256: Option<[u8; 32]>,
}

struct AnimationSidecar(PathBuf);

impl Drop for AnimationSidecar {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Keeps the per-layer transport files (#268) for the whole session and deletes
/// them on drop. The worker reads each layer once at open through its inherited
/// read handle and closes that handle immediately, and the broker drops its own
/// read handles at the end of `open`, so by drop time no handle references these
/// files and the removals succeed. Owning the paths (not the handles) means an
/// early return from `open` still cleans up the files it already wrote.
struct LayerSidecars(Vec<PathBuf>);

/// One layer the caller may rewrite between frames (issue #674).
struct DynamicLayer {
    slot: u32,
    /// Byte length fixed at open: the worker reads exactly this much, and its
    /// PF world was built for these dimensions, so a differently sized update
    /// is rejected rather than resized.
    bytes: usize,
    file: std::fs::File,
}

impl Drop for LayerSidecars {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

impl RenderSession {
    pub fn primary_input_temporal_model(&self) -> &'static str {
        if self.still_primary_sha256.is_some() {
            "static"
        } else {
            "streamed_history_only"
        }
    }
    /// Opens a resident render session. The output slot starts sized to the
    /// render dimensions; an expand-output effect that overruns it grows the
    /// slot in place mid-session (protocol §3, issue #262), so there is no
    /// launch-time output-capacity parameter.
    pub fn open(request: SessionOpenRequest<'_>) -> io::Result<RenderSession> {
        Self::open_with_desktop_policy(
            request,
            WorkerDesktopPolicy::Dedicated,
            None,
            None,
            None,
            &[],
            None,
            false,
        )
    }

    /// Native RGBA input at the requested session depth, including every layer.
    /// Existing callers keep the RGBA8 v3 transport through `open`.
    pub(crate) fn open_native_input(
        request: SessionOpenRequest<'_>,
        interactive: bool,
        layout: Option<DiagnosticWorldLayout>,
    ) -> io::Result<RenderSession> {
        Self::open_with_desktop_policy(
            request,
            if interactive {
                WorkerDesktopPolicy::Current
            } else {
                WorkerDesktopPolicy::Dedicated
            },
            None,
            None,
            layout,
            &[],
            None,
            true,
        )
    }

    /// Opens a private-desktop session with explicit, bounded world variants.
    /// The regular `open` path never supplies this diagnostic-only option.
    pub fn open_diagnostic(
        request: SessionOpenRequest<'_>,
        layout: DiagnosticWorldLayout,
    ) -> io::Result<RenderSession> {
        Self::open_with_desktop_policy(
            request,
            WorkerDesktopPolicy::Dedicated,
            None,
            None,
            Some(layout),
            &[],
            None,
            false,
        )
    }

    pub fn open_diagnostic_with_layer_layouts(
        request: SessionOpenRequest<'_>,
        layout: DiagnosticWorldLayout,
        layer_layouts: &[SessionLayerLayout],
        captures: &[SessionWorldCapture<'_>],
    ) -> io::Result<RenderSession> {
        Self::open_with_desktop_policy(
            request,
            WorkerDesktopPolicy::Dedicated,
            None,
            None,
            Some(layout),
            layer_layouts,
            Some(captures),
            false,
        )
    }

    pub fn open_plugin_data_effect(
        request: SessionOpenRequest<'_>,
        selector: &PluginDataEffectSelector,
    ) -> io::Result<RenderSession> {
        Self::open_with_desktop_policy(
            request,
            WorkerDesktopPolicy::Dedicated,
            None,
            Some(selector),
            None,
            &[],
            None,
            false,
        )
    }

    /// Opens a session for an explicitly interactive GUI harness. This is
    /// intentionally opt-in; normal discovery/render sessions use a private
    /// desktop so plugin UI cannot interrupt the user's desktop.
    pub(crate) fn open_on_current_desktop(
        request: SessionOpenRequest<'_>,
    ) -> io::Result<RenderSession> {
        Self::open_with_desktop_policy(
            request,
            WorkerDesktopPolicy::Current,
            None,
            None,
            None,
            &[],
            None,
            false,
        )
    }

    pub(super) fn open_with_desktop_policy(
        request: SessionOpenRequest<'_>,
        desktop_policy: WorkerDesktopPolicy,
        cluster: Option<ClusterRenderPlugins>,
        plugin_data_selector: Option<&PluginDataEffectSelector>,
        diagnostic_layout: Option<DiagnosticWorldLayout>,
        layer_layouts: &[SessionLayerLayout],
        captures: Option<&[SessionWorldCapture<'_>]>,
        native_input: bool,
    ) -> io::Result<RenderSession> {
        let diagnostic_layout = diagnostic_layout
            .map(|layout| {
                layout.encoded(
                    request.width,
                    request.height,
                    request.pixel_format,
                    request.smart,
                )
            })
            .transpose()?;
        if request.time_step <= 0
            // A zero-duration render (total_time == 0) is valid: the shared
            // RenderTiming::is_valid admits it at current_time == 0, and the
            // one-shot worker renders the single t=0 frame, so the session must
            // too (#272). Only a negative total_time is rejected; per-frame the
            // worker still rejects current_time > total_time, so total_time == 0
            // admits exactly the current_time == 0 frame.
            || request.total_time < 0
            || request.time_scale == 0
            // The worker parses the per-frame current_time.scale as signed
            // 32-bit, so a larger launch time_scale could never render a
            // frame; reject it here instead of failing at the first frame.
            || request.time_scale > i32::MAX as u32
            || request.frame_deadline.is_zero()
        {
            return Err(invalid("render session timing is invalid"));
        }
        // Cluster validation fails fast at open, before any transport work:
        // plugins[0] must be the same artifact the base request names, since
        // the positional argv contract, the launch payload, and the manifest
        // entry all refer to it (design §2.2). The manifest's own structural
        // bounds are enforced by the dispatch when it builds the document.
        if let Some(cluster) = &cluster {
            if plugin_data_selector.is_some() {
                return Err(invalid(
                    "PluginData effect selection is not supported in a cluster session",
                ));
            }
            let launch_sha256 = decode_sha256_hex(request.plugin_sha256)?;
            if cluster.plugins.first().map(|plugin| plugin.expected_sha256) != Some(launch_sha256) {
                return Err(invalid("cluster plugins[0] must match the launch plugin"));
            }
            if cluster.swap_payloads.len() != cluster.plugins.len() {
                return Err(invalid(
                    "cluster swap payloads must parallel the plugin list",
                ));
            }
        }
        let input_pixel_bytes = if native_input {
            request.pixel_format.bytes_per_pixel()
        } else {
            4
        };
        crate::render_request::validate_image_buffer_layout(
            u64::from(request.width),
            u64::from(request.height),
            u64::from(request.width) * input_pixel_bytes,
            input_pixel_bytes,
            None,
            u64::from(MAX_DIMENSION),
            MAX_PIXELS,
            MAX_PIXELS * input_pixel_bytes,
        )?;
        if request.layers.len() > 64 {
            return Err(invalid("render session layer count exceeds 64"));
        }
        if request.layers.iter().any(|layer| layer.slot == 0)
            && (!request.smart || !layer_layouts.is_empty() || cluster.is_some())
        {
            return Err(invalid(
                "still primary requires a non-cluster Smart session without custom layer layouts",
            ));
        }
        for (index, shape) in layer_layouts.iter().enumerate() {
            if !request
                .layers
                .iter()
                .any(|layer| layer.slot == shape.slot && layer.timed.is_none() && !layer.dynamic)
                || layer_layouts[..index]
                    .iter()
                    .any(|other| other.slot == shape.slot)
            {
                return Err(invalid(
                    "secondary world layout slot is missing or duplicated",
                ));
            }
        }
        // Validate each layer. Layer pixels travel as inherited per-layer file
        // HANDLEs (#268), not section slots, so a secondary or timed layer of any
        // representable size renders on the session (no aggregate section cap on
        // layers). Slot dedup mirrors the one-shot layered_image_mode parser
        // exactly (issue #98 W1-4b) so a directly built request accepts and
        // rejects the same sets the one-shot path does: a slot rejects only a
        // second static entry or a timed entry at a rational time already
        // present. A static plus timed entries at one slot is the valid
        // representation of a layer parameter sampled at current_time and at
        // other times, so it is admitted.
        for (index, layer) in request.layers.iter().enumerate() {
            // Same slot and dimension bounds the worker parser enforces.
            if (layer.slot == 0
                && (layer.timed.is_some()
                    || layer.dynamic
                    || layer.width != request.width
                    || layer.height != request.height))
                || layer.slot > crate::parameter_limits::MAX_PARAMETERS
                || layer.width == 0
                || layer.height == 0
                || layer.width > MAX_DIMENSION
                || layer.height > MAX_DIMENSION
                || u64::from(layer.width) * u64::from(layer.height) > MAX_PIXELS
            {
                return Err(invalid(
                    "render session layer slot or dimensions are invalid",
                ));
            }
            if let Some((_, time_scale)) = layer.timed {
                if time_scale == 0 {
                    return Err(invalid("render session timed layer time scale is zero"));
                }
            }
            for other in &request.layers[..index] {
                if other.slot != layer.slot {
                    continue;
                }
                let conflict = match (other.timed, layer.timed) {
                    // Both timed: a collision only when the rational times are
                    // equal (cross-multiplied to avoid dividing).
                    (Some((lt, ls)), Some((rt, rs))) => {
                        i64::from(lt) * i64::from(rs) == i64::from(rt) * i64::from(ls)
                    }
                    // Two static entries at one slot are ambiguous per frame.
                    (None, None) => true,
                    // A static entry plus a timed entry is the valid mix.
                    _ => false,
                };
                if conflict {
                    return Err(invalid("render session layer slots must be unique"));
                }
            }
            // The transported RGBA must match the declared per-layer dimensions
            // exactly; each layer occupies its own primary-independent slot.
            let expected =
                layer.width as usize * layer.height as usize * input_pixel_bytes as usize;
            if layer.rgba.len() != expected {
                return Err(invalid(
                    "render session layer pixels do not match dimensions",
                ));
            }
        }
        // The output slot starts at the render dimensions; an in-session grow
        // (#262) raises the capacity when an expand overruns it.
        let (output_capacity_width, output_capacity_height) = (request.width, request.height);
        let geometry = SessionGeometry {
            width: request.width,
            height: request.height,
            output_capacity_width,
            output_capacity_height,
            pixel_format: request.pixel_format,
            native_input,
            layer_slot_count: request.layers.len() as u32,
        };
        if geometry.section_bytes() as u64 > SECTION_HARD_CAP_BYTES {
            return Err(invalid("render session section exceeds the hard cap"));
        }
        // Smart sessions now carry the same secondary-layer trailer as the
        // classic session (issue #294) and the same static context trailers
        // (mask/spatial/render, issue #331): both ride the positional tail below
        // in the one-shot order, and the worker's smart session command peels
        // them exactly as the classic session command does.
        // A session cannot retry mid-flight, so the one-shot's Auto GPU
        // preflight fallback collapses to open time: Auto without a policy is
        // a CPU session, Auto with a policy is a CUDA session with no CPU
        // retry, and an explicit GPU backend without a policy fails closed
        // here before any transport work.
        let gpu_capable = request.smart && request.pixel_format == RenderPixelFormat::Argb32f;
        let effective_backend = if gpu_capable
            && request.gpu_backend == RenderGpuBackend::Auto
            && request.gpu_runtime_policy.is_none()
        {
            RenderGpuBackend::Cpu
        } else {
            request.gpu_backend
        };
        let gpu_attempt = gpu_capable && runtime_backend(effective_backend).is_some();
        if gpu_attempt && request.gpu_runtime_policy.is_none() {
            return Err(invalid(
                "GPU render requires a session-bound authenticated runtime module policy report; supply gpu_runtime_policy or select the CPU backend",
            ));
        }
        // Issue #816: resident render is in-place only. A non-empty search
        // root set is now part of the protocol rather than a mode selector.
        if request.dependency_search_dirs.is_empty() {
            return Err(invalid(
                "an in-place session requires dependency search directories",
            ));
        }
        if !request.dependencies.is_empty() {
            return Err(invalid(
                "an in-place session resolves dependencies by search directory, not by staged artifact",
            ));
        }
        // A GPU attempt authenticates a single-plugin runtime module policy;
        // combining it with a cluster manifest is out of scope for the
        // cluster session design, so it fails closed rather than widening the
        // trust decision silently.
        if gpu_attempt && cluster.is_some() {
            return Err(invalid(
                "cluster sessions do not carry a GPU runtime module policy",
            ));
        }
        let command = session_command(request.pixel_format, request.smart, effective_backend)?;
        // A pre-encoded payload is bounded here the way the default encoder
        // bounds the one it builds, so no caller can widen the launch argv past
        // the limit the worker's parser is written against.
        let payload = match request.payload_override {
            Some(payload) => {
                if payload.len() > crate::parameter_limits::MAX_PARAMETER_PAYLOAD_BYTES {
                    return Err(invalid(
                        "interactive parameter payload exceeds 1048576 bytes",
                    ));
                }
                payload.to_owned()
            }
            None => encode_default_interactive_payload(request.parameters.unwrap_or_default())?,
        };
        // The sidecar mirrors the one-shot transport: validated bindings,
        // JSON under <repository>/target/image-transport (the only directory
        // the worker's strict sidecar loader accepts), removed when the
        // session ends.
        let animation_sidecar = match request
            .parameter_animation
            .filter(|animations| !animations.is_empty())
        {
            Some(animations) => {
                validate_animation_bindings(request.parameters.unwrap_or_default(), animations)?;
                let bytes = parameter_animation_sidecar_json(animations)?;
                let root = request.repository.join("target/image-transport");
                fs::create_dir_all(&root)?;
                let nonce = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_err(|error| invalid(error.to_string()))?
                    .as_nanos();
                let path = root.join(format!("parameter-animation-session-{nonce}.json"));
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)?
                    .write_all(&bytes)?;
                Some(AnimationSidecar(path))
            }
            None => None,
        };

        let (request_read, request_write) = inheritable_pipe(false)?;
        let (response_read, response_write) = inheritable_pipe(true)?;
        let section_bytes = geometry.section_bytes();
        let mut security = inheritable_security();
        let section = OwnedHandle::new(unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                &mut security,
                PAGE_READWRITE,
                ((section_bytes as u64) >> 32) as u32,
                section_bytes as u32,
                null(),
            )
        })?;
        let view_address = unsafe { MapViewOfFile(section.raw(), FILE_MAP_ALL_ACCESS, 0, 0, 0) };
        if view_address.Value.is_null() {
            return Err(io::Error::last_os_error());
        }
        let mut transport = SessionTransport {
            request_write: Some(request_write),
            section,
            view: view_address.Value as *mut u8,
            section_bytes,
        };
        transport.write_header_u32(MAGIC_OFFSET, HEADER_MAGIC);
        transport.write_header_u32(VERSION_OFFSET, geometry.header_version());
        transport.write_header_u32(DEPTH_CODE_OFFSET, depth_code(request.pixel_format));
        transport.write_header_u32(MAX_WIDTH_OFFSET, request.width);
        transport.write_header_u32(MAX_HEIGHT_OFFSET, request.height);
        transport.write_header_u32(LAYER_SLOT_COUNT_OFFSET, geometry.layer_slot_count);
        transport.write_header_u32(INPUT_GENERATION_OFFSET, 0);
        transport.write_header_u32(OUTPUT_GENERATION_OFFSET, 0);
        transport.write_header_u32(FRAME_WIDTH_OFFSET, request.width);
        transport.write_header_u32(FRAME_HEIGHT_OFFSET, request.height);
        // Layers are static and no longer occupy the section (#268): stream each
        // layer's RGBA8 to its own file under target/image-transport and hand the
        // worker an inherited, path-authenticated read HANDLE. The worker reads it
        // once at open into a private vector and never re-opens a path for *pixel*
        // transport (issue #18 TOCTOU lesson). Broker-written sidecars whose
        // contents are not pixels still travel by path (`--aux-manifest-v1`,
        // `--parameter-animation-v1`, and the audio source of #339); those are
        // read during argv parsing, before the plug-in module is loaded, so no
        // plug-in code is running in that process to swap the leaf. Because the
        // pixels leave the
        // bounded section, layer count/size no longer feed the aggregate section
        // cap, so the one-shot per-file layered path has no capability the session
        // lacks. `layer_files` keeps the broker's inheritable read handles alive
        // through the spawn (dropped at the end of open once the worker inherited
        // its own copies); `layer_sidecars` deletes the files when the session
        // ends. Built incrementally so an early return still cleans up.
        let mut layer_sidecars = LayerSidecars(Vec::with_capacity(request.layers.len()));
        let mut layer_files: Vec<std::fs::File> = Vec::with_capacity(request.layers.len());
        let mut layer_handles: Vec<HANDLE> = Vec::with_capacity(request.layers.len());
        let mut dynamic_layers: Vec<DynamicLayer> = Vec::new();
        if !request.layers.is_empty() {
            let root = request.repository.join("target/image-transport");
            fs::create_dir_all(&root)?;
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|error| invalid(error.to_string()))?
                .as_nanos();
            for (index, layer) in request.layers.iter().enumerate() {
                let path = root.join(format!("layer-session-{nonce}-{index}.rgba"));
                let mut writer = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)?;
                // The file now exists on disk; track it for cleanup BEFORE the
                // fallible write so a mid-write failure (or any later early
                // return) still removes it instead of leaking a partial file.
                layer_sidecars.0.push(path.clone());
                writer.write_all(&layer.rgba)?;
                drop(writer);
                let file = OpenOptions::new().read(true).open(&path)?;
                let handle = file.as_raw_handle() as HANDLE;
                if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) }
                    == 0
                {
                    return Err(io::Error::last_os_error());
                }
                layer_handles.push(handle);
                layer_files.push(file);
                if layer.dynamic {
                    // A second, writable handle to the same file. The worker's
                    // inherited handle is read-only, and this one is not
                    // inheritable, so the plug-in's process can never write the
                    // map it is being shown.
                    dynamic_layers.push(DynamicLayer {
                        slot: layer.slot,
                        bytes: layer.rgba.len(),
                        file: OpenOptions::new().write(true).open(&path)?,
                    });
                }
            }
        }

        let plugin = ApprovedImageArtifact {
            path: request.plugin_path.to_path_buf(),
            expected_sha256: decode_sha256_hex(request.plugin_sha256)?,
            expected_size: fs::metadata(request.plugin_path)?.len(),
        };
        let args_before_plugin = vec![command.to_owned()];
        let mut args_after_plugin = vec![
            request.plugin_sha256.to_ascii_lowercase(),
            payload,
            request.width.to_string(),
            request.height.to_string(),
            request.time_step.to_string(),
            request.total_time.to_string(),
            request.time_scale.to_string(),
        ];
        let companion_transport =
            crate::companion_manifest::write_transport(request.repository, &request.companions)?;
        // The secondary-layer trailer sits ahead of the context trailers in
        // the positional tail (issue #98 W1-4). The pixels travel as inherited
        // file HANDLEs (#268), so each entry now carries its layer's read handle
        // value as the final field (v2): static `slot,w,h,handle`, timed
        // `slot,w,h,time,scale,handle`. The handle is inherited, so its numeric
        // value is identical in the worker; the worker reads exactly w*h*4 bytes
        // from it into the layer's private vector.
        if !request.layers.is_empty() {
            let mixed_depth = layer_layouts
                .iter()
                .any(|shape| shape.pixel_format != request.pixel_format);
            let mut encoded = String::from(if native_input {
                "session-layers:v5|"
            } else if layer_layouts.is_empty() {
                "session-layers:v2|"
            } else if mixed_depth {
                "session-layers:v4|"
            } else {
                "session-layers:v3|"
            });
            for (index, layer) in request.layers.iter().enumerate() {
                if index != 0 {
                    encoded.push(';');
                }
                let handle = layer_handles[index] as usize;
                if native_input {
                    let (time, scale) = layer.timed.unwrap_or((0, 0));
                    encoded.push_str(&format!(
                        "{},{},{},{},{},{},{},{}",
                        layer.slot,
                        layer.width,
                        layer.height,
                        input_pixel_bytes,
                        time,
                        scale,
                        u8::from(layer.dynamic),
                        handle
                    ));
                    continue;
                } else if !layer_layouts.is_empty() {
                    if layer.timed.is_some() || layer.dynamic {
                        return Err(invalid("world layouts require static secondary layers"));
                    }
                    let shape = layer_layouts.iter().find(|shape| shape.slot == layer.slot);
                    let padding = shape.map_or(0, |shape| shape.row_padding);
                    let fill = shape.map_or(0x5a, |shape| shape.padding_byte);
                    let origin_x = shape.map_or(0, |shape| shape.origin_x);
                    let origin_y = shape.map_or(0, |shape| shape.origin_y);
                    let extent = shape
                        .map_or([0, 0, layer.width as i32, layer.height as i32], |shape| {
                            shape.extent
                        });
                    let layer_format =
                        shape.map_or(request.pixel_format, |shape| shape.pixel_format);
                    let bytes = layer_format.bytes_per_pixel() as u32;
                    if padding > 256
                        || padding % bytes != 0
                        || origin_x.unsigned_abs() > MAX_DIMENSION
                        || origin_y.unsigned_abs() > MAX_DIMENSION
                        || extent[0] < 0
                        || extent[1] < 0
                        || extent[2] <= extent[0]
                        || extent[3] <= extent[1]
                        || extent[2] > layer.width as i32
                        || extent[3] > layer.height as i32
                    {
                        return Err(invalid("secondary world layout is invalid"));
                    }
                    if mixed_depth {
                        encoded.push_str(&format!(
                            "{},{},{},{},{},{},{},{},{},{},{},{},{}",
                            layer.slot,
                            layer.width,
                            layer.height,
                            handle,
                            bytes,
                            padding,
                            fill,
                            origin_x,
                            origin_y,
                            extent[0],
                            extent[1],
                            extent[2],
                            extent[3]
                        ));
                    } else {
                        encoded.push_str(&format!(
                            "{},{},{},{},{},{},{},{},{},{},{},{}",
                            layer.slot,
                            layer.width,
                            layer.height,
                            handle,
                            padding,
                            fill,
                            origin_x,
                            origin_y,
                            extent[0],
                            extent[1],
                            extent[2],
                            extent[3]
                        ));
                    }
                    continue;
                }
                match (layer.timed, layer.dynamic) {
                    (Some((time, time_scale)), _) => encoded.push_str(&format!(
                        "{},{},{},{},{},{}",
                        layer.slot, layer.width, layer.height, time, time_scale, handle
                    )),
                    // Five fields, the trailing 1 marking a layer the broker
                    // rewrites between frames (issue #674).
                    (None, true) => encoded.push_str(&format!(
                        "{},{},{},{},1",
                        layer.slot, layer.width, layer.height, handle
                    )),
                    (None, false) => encoded.push_str(&format!(
                        "{},{},{},{}",
                        layer.slot, layer.width, layer.height, handle
                    )),
                }
            }
            args_after_plugin.push(encoded);
        }
        // Static context trailers ride the positional tail in the one-shot
        // order (mask, spatial, render), ahead of the auxiliary option pairs
        // the worker peels first.
        if let Some(mask) = &request.mask_trailer {
            args_after_plugin.push(mask.clone());
        }
        if let Some(spatial) = &request.spatial_trailer {
            args_after_plugin.push(spatial.clone());
        }
        if let Some(render_environment) = &request.render_environment_trailer {
            args_after_plugin.push(render_environment.clone());
        }
        // The audio trailer sits after the context trailers so the worker peels it
        // first and the context/layer chain keeps the positions it already had
        // (issue #339). Auxiliary option pairs are stripped before any of this.
        if let Some(audio) = &request.audio_trailer {
            args_after_plugin.push(audio.clone());
        }
        // Auxiliary option pairs ride argv's tail; the worker peels them
        // before the positional session contract (strip_auxiliary_options)
        // and validates each strictly. The broker pre-checks the path shapes
        // so a misconfigured request fails fast at open instead of as an
        // opaque worker exit on the first frame.
        if !request.alpha_as_coverage_params.is_empty() {
            // Same validation and encoding as the one-shot path
            // (image_render.rs): sorted, unique, slot <= MAX_PARAMETERS. The worker's
            // shared auxiliary hook parses this identically for the session and
            // one-shot Render entries.
            let mut slots = request.alpha_as_coverage_params.to_vec();
            slots.sort_unstable();
            if slots.windows(2).any(|pair| pair[0] == pair[1])
                || slots
                    .iter()
                    .any(|slot| *slot > crate::parameter_limits::MAX_PARAMETERS)
            {
                return Err(invalid("alpha-as-coverage parameter slots are invalid"));
            }
            args_after_plugin.extend([
                "--alpha-as-coverage-v1".to_owned(),
                slots
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            ]);
        }
        if let Some(manifest) = request.aux_manifest {
            if !manifest.is_absolute() || !manifest.is_file() {
                return Err(invalid("aux manifest must be an absolute path to a file"));
            }
            args_after_plugin.extend([
                "--aux-manifest-v1".to_owned(),
                manifest.to_string_lossy().into_owned(),
            ]);
        }
        if let Some(requested) = request.world_dump_dir {
            // The one-shot managed dump resolver enforces the broker's dump
            // boundary (canonically under <repository>/target) and the
            // fresh-directory rule, since the worker never clears snapshots
            // it does not overwrite.
            let dump =
                crate::image_render::resolve_managed_dump_dir(request.repository, requested, true)?;
            args_after_plugin.extend([
                "--dump-worlds-v1".to_owned(),
                dump.path.to_string_lossy().into_owned(),
            ]);
        }
        let mut capture_handles = Vec::new();
        for capture in captures.unwrap_or_default() {
            if capture.stage.is_empty()
                || capture.stage.len() > 96
                || !capture
                    .stage
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                || !(capture.stage
                    == if request.smart {
                        "smart-input"
                    } else {
                        "classic-input"
                    }
                    || capture.stage.starts_with(if request.smart {
                        "smart-layer-slot"
                    } else {
                        "classic-layer-slot"
                    }))
            {
                return Err(invalid("world capture stage is invalid for this session"));
            }
            if capture_handles.len() >= 16
                || captures
                    .unwrap_or_default()
                    .iter()
                    .filter(|other| other.stage == capture.stage)
                    .count()
                    != 1
            {
                return Err(invalid("world capture stages must be unique and bounded"));
            }
            let handle = capture.file.as_raw_handle() as HANDLE;
            if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) }
                == 0
            {
                return Err(io::Error::last_os_error());
            }
            args_after_plugin.extend([
                "--capture-world-handle-v1".to_owned(),
                format!("{}|{}", capture.stage, handle as usize),
            ]);
            capture_handles.push(handle);
        }
        if request.output_checksum_detail {
            args_after_plugin.extend(["--output-checksum-detail-v1".to_owned(), "1".to_owned()]);
        }
        if let Some(fill) = crate::memory_fill::current() {
            args_after_plugin.extend(["--memory-fill-v1".to_owned(), fill]);
            if let Some((handle, _)) = crate::memory_fill::current_log() {
                args_after_plugin
                    .extend(["--memory-fill-log-handle-v1".to_owned(), handle.to_string()]);
                capture_handles.push(handle as HANDLE);
            }
        }
        if let Some(layout) = &diagnostic_layout {
            args_after_plugin.extend(["--render-diagnostic-layout-v1".to_owned(), layout.clone()]);
        }
        // Conformance render settings ride the same shared auxiliary option the
        // one-shot path forwards (#275); the worker peels it from the tail and
        // feeds it to its report only (the pixels are already pre-transformed by
        // the broker on both routes), so a conformance render reports the same
        // render_settings block on the session and one-shot routes.
        if let Some(settings) = request.conformance_render_settings {
            args_after_plugin.extend([
                "--conformance-render-settings-v1".to_owned(),
                settings.to_owned(),
            ]);
        }
        if let Some(sidecar) = &animation_sidecar {
            args_after_plugin.extend([
                "--parameter-animation-v1".to_owned(),
                sidecar.0.to_string_lossy().into_owned(),
            ]);
        }
        if let Some(transport) = &companion_transport {
            // Auxiliary pairs must be at argv's tail. The worker strips them
            // backwards before interpreting any layer/context positional
            // trailers, so inserting this beside the fixed session arguments
            // makes every layered companion launch malformed.
            args_after_plugin.extend([
                "--companion-manifest-v1".to_owned(),
                transport.path().to_string_lossy().into_owned(),
            ]);
        }
        append_plugin_data_selector_args(&mut args_after_plugin, plugin_data_selector)?;
        if let Some(camera) = &request.camera_trailer {
            args_after_plugin.extend(["--scene-camera-v1".to_owned(), camera.clone()]);
        }
        // The session always launches at the render dimensions; an expand grows
        // the output slot in place mid-session (#262), so there is no launch-time
        // output-capacity trailer.
        // A GPU render carries its authenticated policy's modules to the render
        // worker as an AEXRMA1 manifest (#300): the worker parses it so the GPU
        // runtime DLLs it loads classify as authorized `policy` in the required
        // module audit instead of `unknown` (which fails the audit and the GPU
        // device setup). The transport is retained by RenderSession so an
        // in-place worker can read it during admission without a launch/drop race.
        let mut dependencies = request.dependencies;
        let _runtime_authorization = if gpu_attempt {
            let policy_input = request
                .gpu_runtime_policy
                .expect("gpu attempt was validated to carry a policy at open");
            crate::gpu_runtime_policy_generator::validate_active_gpu_policy(policy_input.policy)?;
            let backend =
                runtime_backend(effective_backend).expect("GPU attempt has a runtime backend");
            // Reuse the preflight's session identity so the manifest the worker
            // parses matches the identity the report was authenticated against
            // below, keeping the manifest/report/session binding intact
            // (#301 review).
            let transport = crate::runtime_module_authorization::prepare_runtime_authorization_transport_with_identity(
                    request.repository,
                    policy_input.policy,
                    backend,
                    policy_input.session_identity,
                )?;
            transport.append_launch(
                !request.dependency_search_dirs.is_empty(),
                &mut args_after_plugin,
                &mut dependencies,
            );
            Some(transport)
        } else {
            None
        };
        let mut inherited_sidecars = layer_handles.clone();
        inherited_sidecars.extend(capture_handles);
        let child_handles = SessionChildHandles {
            request_read: request_read.raw(),
            response_write: response_write.raw(),
            section: transport.section.raw(),
            // Per-layer inherited read handles (#268); their numeric values also
            // ride the session-layers trailer so the worker knows which handle
            // carries which layer.
            layers: inherited_sidecars,
        };
        let mut cluster_state = None;
        let mut in_place_transport = None;
        let process = if let Some(cluster) = cluster {
            let cluster_dispatch = crate::secure_image_dispatch::SecureInPlaceClusterDispatch {
                repository: request.repository,
                worker_kind: if request.smart {
                    WorkerKind::Smart
                } else {
                    WorkerKind::Classic
                },
                plugins: cluster.plugins,
                dependency_search_dirs: request.dependency_search_dirs.clone(),
                positional_plugin: true,
                swap_payloads: Some(&cluster.swap_payloads),
                module_bound: cluster.module_bound,
                args_before_plugin: &args_before_plugin,
                args_after_plugin: &args_after_plugin,
                launch_environment: request.launch_environment.clone(),
            };
            let launch = match desktop_policy {
                WorkerDesktopPolicy::Dedicated => {
                    crate::secure_image_dispatch::dispatch_secure_in_place_cluster_session(
                        cluster_dispatch,
                        &child_handles,
                    )?
                }
                WorkerDesktopPolicy::Current => {
                    crate::secure_image_dispatch::dispatch_secure_in_place_cluster_session_with_policy(
                        cluster_dispatch,
                        &child_handles,
                        WorkerDesktopPolicy::Current,
                    )?
                }
            };
            cluster_state = Some(ClusterSessionState {
                plugin_count: launch.manifest.plugin_count() as u32,
                current_plugin_index: 0,
            });
            in_place_transport = Some(launch.transport);
            launch.process
        } else {
            let dispatch = SecureImageDispatch {
                repository: request.repository,
                worker_kind: if request.smart {
                    WorkerKind::Smart
                } else {
                    WorkerKind::Classic
                },
                plugin,
                dependencies,
                dependency_search_dirs: request.dependency_search_dirs.clone(),
                args_before_plugin: &args_before_plugin,
                args_after_plugin: &args_after_plugin,
                timeout: Some(request.frame_deadline),
                launch_environment: request.launch_environment.clone(),
            };
            if gpu_attempt {
                let policy_input = request
                    .gpu_runtime_policy
                    .expect("gpu attempt was validated to carry a policy at open");
                let backend =
                    runtime_backend(effective_backend).expect("GPU attempt has a runtime backend");
                let report = authenticate_gpu_worker_report(
                    policy_input.module_report_json,
                    &policy_input.session_identity,
                    backend,
                    WorkerModuleValidation {
                        policy: policy_input.policy,
                        sealed: policy_input.sealed_modules,
                        trusted: policy_input.trusted_modules,
                        system32: policy_input.system32,
                    },
                )?;
                match desktop_policy {
                    WorkerDesktopPolicy::Dedicated => dispatch_secure_gpu_image_session(
                        dispatch,
                        GpuRuntimeAuthorization {
                            backend,
                            session_identity: policy_input.session_identity,
                            module_report: &report,
                        },
                        &child_handles,
                    )?,
                    WorkerDesktopPolicy::Current => {
                        crate::secure_image_dispatch::dispatch_secure_gpu_image_session_on_current_desktop(
                            dispatch,
                            GpuRuntimeAuthorization {
                                backend,
                                session_identity: policy_input.session_identity,
                                module_report: &report,
                            },
                            &child_handles,
                        )?
                    }
                }
            } else {
                match desktop_policy {
                    WorkerDesktopPolicy::Dedicated => {
                        dispatch_secure_image_session(dispatch, &child_handles)?
                    }
                    WorkerDesktopPolicy::Current => {
                        crate::secure_image_dispatch::dispatch_secure_image_session_on_current_desktop(
                            dispatch,
                            &child_handles,
                        )?
                    }
                }
            }
        };
        // The worker inherited its copies; dropping the broker's child-side
        // ends turns a worker exit into pipe EOF instead of a hang.
        drop(request_read);
        drop(response_write);

        let (sender, receiver) = mpsc::channel::<SessionEvent>();
        let response_handle = response_read.take() as usize;
        let reader_sender = sender.clone();
        let response_limit =
            std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(MAX_MESSAGE_BYTES));
        let reader_limit = response_limit.clone();
        thread::spawn(move || {
            let handle = response_handle as HANDLE;
            let _owner = match OwnedHandle::new(handle) {
                Ok(owner) => owner,
                Err(_) => return,
            };
            loop {
                let mut prefix = [0u8; 4];
                if !read_exact_handle(handle, &mut prefix) {
                    // EOF before a frame starts is the normal end of the
                    // stream (worker exit); the process watcher reports it.
                    return;
                }
                let length = u32::from_le_bytes(prefix) as usize;
                if length == 0 || length > reader_limit.load(std::sync::atomic::Ordering::Acquire) {
                    let _ = reader_sender.send(SessionEvent::ReaderViolation);
                    return;
                }
                let mut body = vec![0u8; length];
                if !read_exact_handle(handle, &mut body) {
                    // A truncated body after a valid prefix is a framing
                    // violation, not a clean end of stream.
                    let _ = reader_sender.send(SessionEvent::ReaderViolation);
                    return;
                }
                if reader_sender.send(SessionEvent::Message(body)).is_err() {
                    return;
                }
            }
        });
        // Process-death watcher (protocol §7): pipe EOF alone cannot signal a
        // dead worker when a descendant keeps the inherited response pipe
        // handle open, so the frame wait also observes the process handle.
        let watched_process = process.duplicated_process_handle()?;
        thread::spawn(move || {
            use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};
            let handle = watched_process as HANDLE;
            unsafe {
                WaitForSingleObject(handle, INFINITE);
                CloseHandle(handle);
            }
            let _ = sender.send(SessionEvent::ProcessExited);
        });

        Ok(RenderSession {
            process: Some(process),
            collected: None,
            transport,
            receiver,
            process_exit_observed: false,
            geometry,
            time_scale: request.time_scale,
            total_time: request.total_time,
            frame_deadline: request.frame_deadline,
            invalidation: None,
            independent_cases: false,
            last_case_report: None,
            response_limit,
            last_output_generation: 0,
            frames_ok: 0,
            frames_errored: 0,
            memory_monitor: crate::memory_diagnostics::MemoryMonitor::default(),
            smart_output_untouched_frames: 0,
            parameter_update_frames: 0,
            opened: Instant::now(),
            plugin_sha256: request.plugin_sha256.to_ascii_lowercase(),
            smart: request.smart,
            cluster: cluster_state,
            _in_place_transport: in_place_transport,
            _companion_transport: companion_transport,
            _runtime_authorization,
            _animation_sidecar: animation_sidecar,
            _layer_sidecars: layer_sidecars,
            dynamic_layers,
            still_primary_sha256: request
                .layers
                .iter()
                .find(|layer| layer.slot == 0)
                .map(|layer| Sha256::digest(&layer.rgba).into()),
        })
    }

    pub fn invalidation(&self) -> Option<&SessionInvalidation> {
        self.invalidation.as_ref()
    }

    /// Bounded advisory telemetry; it never determines frame/session validity.
    pub fn memory_advisory(&self) -> Value {
        self.memory_monitor.report()
    }

    fn collect_exit(&mut self, wait: Duration) {
        if self.collected.is_some() {
            return;
        }
        let Some(process) = self.process.take() else {
            return;
        };
        self.collected = Some(match process.finish(Some(wait)) {
            Ok(result) => CollectedExit {
                result: Some(result),
                error: None,
            },
            Err(error) => CollectedExit {
                result: None,
                error: Some(error.to_string()),
            },
        });
    }

    pub(super) fn invalidate(
        &mut self,
        reason: &'static str,
        detail: String,
        terminate: bool,
        wait: Duration,
    ) -> io::Error {
        if terminate {
            if let Some(process) = self.process.as_ref() {
                let _ = process.terminate_job();
            }
        }
        self.collect_exit(wait);
        self.invalidation = Some(SessionInvalidation { reason, detail });
        let stored = self.invalidation.as_ref().expect("just stored");
        invalid(format!(
            "render session invalidated ({}): {}",
            stored.reason, stored.detail
        ))
    }

    /// Replaces the pixels of a layer opened as `dynamic` (issue #674), for
    /// every frame from the next one on.
    ///
    /// The worker re-reads the layer before each frame it renders, and this
    /// session is the only writer, so the ordering that keeps a frame from
    /// seeing half an update is the request/response cycle itself: write here,
    /// then send the frame and wait for its reply. Calling this while a frame
    /// is in flight is not possible through `&mut self`.
    ///
    /// Geometry is fixed at open, so an update of a different length is
    /// rejected: the worker's PF world was built for the opening dimensions and
    /// would otherwise read past what it was handed.
    pub fn update_dynamic_layer(&mut self, slot: u32, rgba: &[u8]) -> io::Result<()> {
        if let Some(invalidation) = &self.invalidation {
            return Err(invalid(format!(
                "render session is invalidated ({}): {}",
                invalidation.reason, invalidation.detail
            )));
        }
        let Some(layer) = self
            .dynamic_layers
            .iter_mut()
            .find(|layer| layer.slot == slot)
        else {
            return Err(invalid(format!(
                "layer slot {slot} was not opened as a dynamic layer"
            )));
        };
        if rgba.len() != layer.bytes {
            return Err(invalid(format!(
                "dynamic layer {slot} was opened for {} bytes but the update carries {}",
                layer.bytes,
                rgba.len()
            )));
        }
        layer.file.seek(SeekFrom::Start(0))?;
        layer.file.write_all(rgba)?;
        layer.file.flush()?;
        Ok(())
    }

    /// Protocol §7's three-way frame wait: the response channel, the process
    /// handle (via the watcher event), and the deadline. After a process-death
    /// event, a short drain still honors a frame_done the worker flushed
    /// before dying rather than racing the watcher. `deadline` is the single
    /// wall-clock instant for the whole dispatched frame, carried across a
    /// resize/grow handshake (#262) so an expand frame honors one watchdog
    /// rather than a fresh deadline per control message.
    pub(super) fn await_frame_response(&mut self, deadline: Instant) -> FrameWait {
        loop {
            let mut remaining = deadline.saturating_duration_since(Instant::now());
            if self.process_exit_observed {
                remaining = remaining.min(PROCESS_EXIT_DRAIN);
            }
            if remaining.is_zero() {
                return if self.process_exit_observed {
                    FrameWait::WorkerGone
                } else {
                    FrameWait::Deadline
                };
            }
            match self.receiver.recv_timeout(remaining) {
                Ok(SessionEvent::Message(body)) => return FrameWait::Message(body),
                Ok(SessionEvent::ReaderViolation) => return FrameWait::FramingViolation,
                Ok(SessionEvent::ProcessExited) => self.process_exit_observed = true,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return if self.process_exit_observed {
                        FrameWait::WorkerGone
                    } else {
                        FrameWait::Deadline
                    };
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return FrameWait::WorkerGone,
            }
        }
    }

    /// Ends the session: sends `close`, drops the request pipe so even an
    /// unresponsive worker sees EOF, collects the exit, and returns a summary
    /// including the worker's final stdout report when one was produced.
    pub fn close(mut self) -> Value {
        if self.invalidation.is_none() && self.process.is_some() {
            // The exit contract (protocol §7): a normal worker exit happens
            // only AFTER the broker's close handshake. A worker that is
            // already gone, an unsolicited queued response, or a failed close
            // send is an invalidation even when the exit code and the final
            // report look clean.
            loop {
                match self.receiver.try_recv() {
                    Ok(SessionEvent::ProcessExited) => self.process_exit_observed = true,
                    Ok(SessionEvent::ReaderViolation) => {
                        self.invalidation = Some(SessionInvalidation {
                            reason: "response_framing_violation",
                            detail: "the worker broke the response framing before close".into(),
                        });
                        break;
                    }
                    Ok(SessionEvent::Message(_)) => {
                        self.invalidation = Some(SessionInvalidation {
                            reason: "unsolicited_response",
                            detail: "a response arrived with no frame in flight before close"
                                .into(),
                        });
                        break;
                    }
                    Err(_) => break,
                }
            }
            // The watcher event is asynchronous, so also check the process
            // handle synchronously: a descendant can keep the request pipe
            // writable after the worker died, letting the close write succeed
            // against a worker that never received it.
            if self.process_exit_observed
                || self
                    .process
                    .as_ref()
                    .is_some_and(SecureSessionProcess::has_exited)
            {
                self.process_exit_observed = true;
            }
            if self.invalidation.is_none() && self.process_exit_observed {
                self.invalidation = Some(SessionInvalidation {
                    reason: "premature_exit",
                    detail: "the worker exited before the close handshake".into(),
                });
            }
            if self.invalidation.is_none()
                && !self.transport.send_message("{\"v\":1,\"type\":\"close\"}")
            {
                // The liveness check above races the send: a worker that exits
                // between the two breaks the pipe, and reporting the failed
                // write would name the symptom instead of the exit that caused
                // it. Re-check before deciding which of the two this was.
                self.process_exit_observed =
                    self.process_exit_observed || settled_as_exited(self.process.as_ref());
                self.invalidation = Some(if self.process_exit_observed {
                    SessionInvalidation {
                        reason: "premature_exit",
                        detail: "the worker exited before the close handshake".into(),
                    }
                } else {
                    SessionInvalidation {
                        reason: "close_send_failed",
                        detail: "the close message could not be delivered".into(),
                    }
                });
            }
        }
        self.transport.close_request_pipe();
        self.collect_exit(CLOSE_COLLECT_TIMEOUT);
        let elapsed_ms = self.opened.elapsed().as_millis();
        let collected = self.collected.take();
        let (worker, final_report) = match &collected {
            Some(CollectedExit {
                result: Some(result),
                ..
            }) => {
                let report: Option<Value> =
                    crate::worker_module_audit::parse_report_prefix(&result.stdout).ok();
                let mut diagnostics = isolated_worker_diagnostics(result, elapsed_ms);
                // The facade counters ride the diagnostics rather than only the
                // final report, so a corpus sweep can read them off an ordinary
                // record instead of needing `--close-report` (issue #1264).
                // The block is windowed per plug-in in the worker, so after a
                // cluster swap it describes the plug-in current at close, not
                // the launch-time one this close names by hash. After a swap
                // that failed at the load step (exit 25) it covers only that
                // failed attempt; a swap rejected before the outgoing plug-in
                // was unloaded leaves the outgoing plug-in's window intact. The sibling
                // `unsupported_suite_calls` is not propagated here (the close
                // never carried it), so on this path the positive half stands
                // alone: read `trap_count` for the negative half.
                if let Some(report) = &report {
                    propagate_bee_facade(&mut diagnostics, report);
                }
                (
                    json!({
                        "classification": result.classification.as_str(),
                        "exit_code": result.exit_code,
                        "diagnostics": diagnostics,
                    }),
                    report,
                )
            }
            Some(CollectedExit {
                error: Some(error), ..
            }) => (json!({ "collection_error": error }), None),
            _ => (
                json!({ "collection_error": "worker was never collected" }),
                None,
            ),
        };
        // A worker can accept the close write and then crash before producing
        // its terminal report.  The pre-send liveness checks cannot classify
        // that ordering, but leaving it as `invalidated=false` makes the close
        // summary contradict the collected OS outcome.  Preserve a distinct
        // reason so callers can separate this from a pre-handshake exit and
        // continue to gate any recovery on the exact crash/report evidence.
        if self.invalidation.is_none()
            && final_report.is_none()
            && matches!(
                &collected,
                Some(CollectedExit {
                    result: Some(result),
                    ..
                }) if result.classification == crate::ExitClassification::Crashed
            )
        {
            self.invalidation = Some(SessionInvalidation {
                reason: "worker_exited_during_close",
                detail: "the worker crashed after the close request but before its final report"
                    .into(),
            });
        }
        // Cluster sessions check the final report's module audit against the
        // launch manifest's declared set (design §5), replacing the one-shot
        // fixed-cap validator the cluster dispatch disabled at launch. Since
        // issue #730 the outcome is recorded on the close report instead of
        // invalidating the session: the module list explains observations
        // (a runtime DLL difference can change pixels), it does not decide
        // whether the frames were valid.
        let module_audit_warning = match (&self.cluster, &collected) {
            (
                Some(cluster),
                Some(CollectedExit {
                    result: Some(result),
                    ..
                }),
            ) if result.classification == crate::ExitClassification::Ok => {
                let _ = cluster;
                crate::worker_module_audit::observe_in_place_cluster_audit(
                    &result.stdout,
                    result.stdout_truncated,
                )
            }
            _ => None,
        };
        let session_clean = self.invalidation.is_none()
            && matches!(
                &collected,
                Some(CollectedExit { result: Some(result), .. })
                    if result.classification == crate::ExitClassification::Ok
            )
            && final_report
                .as_ref()
                .is_some_and(|report| validate_final_report(report, self.smart).is_ok());
        json!({
            "stage": "render_session_close",
            "render_path": if self.smart { "smart" } else { "classic" },
            "plugin_sha256": self.plugin_sha256,
            "pixel_format": self.geometry.pixel_format.report_name(),
            "width": self.geometry.width,
            "height": self.geometry.height,
            "frames_ok": self.frames_ok,
            "frames_errored": self.frames_errored,
            "smart_output_untouched_frames": self.smart_output_untouched_frames,
            "parameter_update_frames": self.parameter_update_frames,
            "invalidated": self.invalidation.is_some(),
            "invalidated_reason": self.invalidation.as_ref().map(|invalidation| json!({
                "reason": invalidation.reason,
                "detail": invalidation.detail,
            })),
            "module_audit_warning": module_audit_warning,
            "memory_advisory": self.memory_advisory(),
            "worker": worker,
            "final_report": final_report,
            "session_clean": session_clean,
            "plugin_world_leak_warning": final_report.as_ref().and_then(|r| r.get("plugin_world_leak_warning")),
            "plugin_leaked_worlds_reclaimed": final_report.as_ref().and_then(|r| r.get("plugin_leaked_worlds_reclaimed")),
            "plugin_leaked_world_bytes_reclaimed": final_report.as_ref().and_then(|r| r.get("plugin_leaked_world_bytes_reclaimed")),
        })
    }
}
