#[cfg(windows)]
use super::preflight::{DispatchIdentity, TaskResult};
#[cfg(windows)]
use sha2::{Digest, Sha256};
#[cfg(windows)]
use std::io::Read;
#[cfg(windows)]
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::sync::mpsc;
#[cfg(windows)]
use std::{fs, thread};

const INTERACTIVE_CAPABILITY_VERSION: u32 = 1;
const PF_OUTFLAG2_SUPPORTS_GPU_RENDER_F32: u64 = 1 << 25;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct InspectedRenderCapability {
    pub(super) smart_render_advertised: bool,
    pub(super) out_flags2: u64,
}

impl InspectedRenderCapability {
    pub(super) const fn gpu_render_f32_advertised(self) -> bool {
        self.out_flags2 & PF_OUTFLAG2_SUPPORTS_GPU_RENDER_F32 != 0
    }
}

pub(super) fn inspected_render_capability(
    report: &serde_json::Value,
) -> Result<InspectedRenderCapability, String> {
    let diagnostics = report
        .get("worker_diagnostics")
        .and_then(serde_json::Value::as_object)
        .ok_or("inspection has no worker diagnostics")?;
    let out_flags2 = diagnostics
        .get("advertised_out_flags2")
        .and_then(serde_json::Value::as_u64)
        .ok_or("inspection has no valid advertised_out_flags2")?;
    let smart_render_advertised = diagnostics
        .get("smart_render_advertised")
        .and_then(serde_json::Value::as_bool)
        .ok_or("inspection has no valid smart_render_advertised")?;
    let bit_advertised = out_flags2 & (1 << 10) != 0;
    if smart_render_advertised != bit_advertised {
        return Err("inspection SmartFX capability contradicts advertised_out_flags2".into());
    }
    Ok(InspectedRenderCapability {
        smart_render_advertised,
        out_flags2,
    })
}

pub(super) fn selected_interactive_session_selection(
    capability: InspectedRenderCapability,
    requested_smart: bool,
    manual_override: bool,
) -> Result<aexcompat_broker::image_render::InteractiveSessionSelection, String> {
    use aexcompat_broker::image_render::{
        InteractiveCapabilitySource, InteractiveRenderPath, InteractiveSessionSelection,
    };
    // A descriptor proves only its advertised path.  Keep the GUI override
    // state for diagnostics, but reject a cross-path choice before either the
    // resident or isolated one-shot transport can dispatch it.  A same-path
    // explicit choice is still meaningful provenance in the receipt.
    if requested_smart != capability.smart_render_advertised {
        return Err(
            "unsupported_override: requested path is not advertised by the inspected AEX".into(),
        );
    }
    let path = if requested_smart {
        InteractiveRenderPath::SmartFx
    } else {
        InteractiveRenderPath::Classic
    };
    let source = match (manual_override, requested_smart) {
        (false, true) => InteractiveCapabilitySource::AdvertisedSmart,
        (false, false) => InteractiveCapabilitySource::AdvertisedClassic,
        (true, true) => InteractiveCapabilitySource::ManualSmart,
        (true, false) => InteractiveCapabilitySource::ManualClassic,
    };
    InteractiveSessionSelection::new(
        path,
        source,
        INTERACTIVE_CAPABILITY_VERSION,
        capability.out_flags2,
    )
    .map_err(|error| error.to_string())
}

/// Static configuration a resident render session was opened with (issue
/// #107). A key change means the running worker cannot carry the next render:
/// the session thread closes it and opens a fresh one (SEQUENCE_SETUP runs
/// again; the reopen is visible in the report's `resident_session` facts).
#[cfg(windows)]
#[derive(Clone, PartialEq)]
pub(super) struct LiveSessionKey {
    pub(super) plugin_sha256: String,
    pub(super) input_content_sha256: [u8; 32],
    /// Identity of every approved dependency: staged basename, size, and
    /// content hash. The sealed tree stages dependencies by basename, so a
    /// renamed DLL with identical bytes still needs a fresh session.
    pub(super) dependency_identities: Vec<String>,
    /// Canonical operator-approved runtime roots. A root-set change must
    /// reopen the worker even when every explicit DLL identity is unchanged.
    pub(super) dependency_search_dirs: Vec<PathBuf>,
    /// Parameter structure only (slots, kinds, ranges, choices); values ride
    /// each frame's v:2 message and must not force a reopen.
    pub(super) parameter_signature: String,
    /// The inspection snapshot includes path, provenance, schema version, and
    /// capability identity, so each of those changes forces a clean reopen.
    pub(super) selection: aexcompat_broker::image_render::InteractiveSessionSelection,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pixel_format: aexcompat_broker::image_render::RenderPixelFormat,
    pub(super) gpu_backend: aexcompat_broker::image_render::RenderGpuBackend,
    pub(super) auto_opencl: bool,
    pub(super) time_step: i32,
    pub(super) total_time: i32,
    pub(super) time_scale: u32,
}

// Platform-independent (and unit-tested) even though the resident session
// that consumes it is Windows-only.
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn parameter_structure_signature(
    parameters: &[aexcompat_broker::image_render::InteractiveParameter],
) -> String {
    serde_json::to_string(
        &parameters
            .iter()
            .map(|parameter| {
                serde_json::json!({
                    "slot": parameter.slot,
                    "kind": parameter.kind,
                    "name": parameter.name,
                    "minimum": parameter.minimum,
                    "maximum": parameter.maximum,
                    "choices": parameter.choices,
                    "component_count": parameter.component_count,
                })
            })
            .collect::<Vec<_>>(),
    )
    .unwrap_or_default()
}

#[cfg(windows)]
pub(super) struct LiveRenderRequest {
    pub(super) repository: PathBuf,
    pub(super) plugin_path: PathBuf,
    pub(super) plugin_sha256: String,
    pub(super) dependencies: Vec<aexcompat_broker::secure_image_dispatch::ApprovedImageArtifact>,
    pub(super) dependency_search_dirs: Vec<PathBuf>,
    pub(super) parameters: Vec<aexcompat_broker::image_render::InteractiveParameter>,
    pub(super) selection: aexcompat_broker::image_render::InteractiveSessionSelection,
    pub(super) input_path: PathBuf,
    pub(super) timing: aexcompat_broker::image_render::RenderTiming,
    pub(super) pixel_format: aexcompat_broker::image_render::RenderPixelFormat,
    pub(super) gpu_backend: aexcompat_broker::image_render::RenderGpuBackend,
    pub(super) auto_opencl: bool,
    pub(super) output: PathBuf,
    pub(super) write_output_png: bool,
    pub(super) preview_downsample: u8,
    pub(super) respond: mpsc::Sender<TaskResult>,
    pub(super) identity: DispatchIdentity,
    pub(super) diagnostic_eligible: bool,
}

#[cfg(windows)]
pub(super) enum LiveCommand {
    Render(Box<LiveRenderRequest>),
    /// AEX change, approval invalidation, or shutdown: the resident worker
    /// must not outlive the selection it was opened for.
    Close,
}

#[cfg(windows)]
pub(super) struct LiveSessionHandle {
    pub(super) sender: mpsc::Sender<LiveCommand>,
}

#[cfg(windows)]
pub(super) struct DecodedInput {
    path: PathBuf,
    file_size: u64,
    modified: Option<std::time::SystemTime>,
    content_sha256: [u8; 32],
    width: u32,
    height: u32,
    rgba: std::sync::Arc<Vec<u8>>,
    scaled_cache: Option<(u8, u32, u32, std::sync::Arc<Vec<u8>>)>,
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(super) fn downsample_rgba_box(
    rgba: &[u8],
    width: u32,
    height: u32,
    divisor: u8,
) -> (u32, u32, Vec<u8>) {
    let div = u32::from(divisor);
    let expected_len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4));
    if div <= 1
        || width < div * 2
        || height < div * 2
        || expected_len.is_none_or(|len| rgba.len() < len)
    {
        return (width, height, rgba.to_vec());
    }
    let out_w = (width / div).max(1);
    let out_h = (height / div).max(1);
    let out_w_usize = out_w as usize;
    let mut out = vec![0u8; out_w_usize * (out_h as usize) * 4];
    let block_area = div * div;
    let half = block_area / 2;
    let src_stride = (width as usize) * 4;
    for oy in 0..out_h {
        let sy0 = oy * div;
        for ox in 0..out_w {
            let sx0 = ox * div;
            let mut sum = [0u32; 4];
            for dy in 0..div {
                let row = ((sy0 + dy) as usize) * src_stride;
                for dx in 0..div {
                    let offset = row + ((sx0 + dx) as usize) * 4;
                    sum[0] += u32::from(rgba[offset]);
                    sum[1] += u32::from(rgba[offset + 1]);
                    sum[2] += u32::from(rgba[offset + 2]);
                    sum[3] += u32::from(rgba[offset + 3]);
                }
            }
            let dst = ((oy as usize) * out_w_usize + (ox as usize)) * 4;
            out[dst] = ((sum[0] + half) / block_area) as u8;
            out[dst + 1] = ((sum[1] + half) / block_area) as u8;
            out[dst + 2] = ((sum[2] + half) / block_area) as u8;
            out[dst + 3] = ((sum[3] + half) / block_area) as u8;
        }
    }
    (out_w, out_h, out)
}

#[cfg(windows)]
impl DecodedInput {
    fn rgba_for_divisor(&mut self, divisor: u8) -> (u32, u32, std::sync::Arc<Vec<u8>>) {
        if divisor <= 1 {
            return (self.width, self.height, self.rgba.clone());
        }
        if let Some((cached_div, w, h, buf)) = &self.scaled_cache
            && *cached_div == divisor
        {
            return (*w, *h, buf.clone());
        }
        let (w, h, scaled) = downsample_rgba_box(&self.rgba, self.width, self.height, divisor);
        let arc = std::sync::Arc::new(scaled);
        self.scaled_cache = Some((divisor, w, h, arc.clone()));
        (w, h, arc)
    }
}

#[cfg(windows)]
pub(super) struct CachedOpenClPolicy {
    plugin_sha256: String,
    dependency_identities: Vec<String>,
    prepared: aexcompat_broker::image_render::PreparedGpuRuntimePolicy,
}

/// State owned by the GUI's single background session thread (issue #107
/// design: one async session thread inside the GUI process drives the
/// out-of-process resident worker; the UI thread never blocks on it).
#[cfg(windows)]
pub(super) struct LiveSessionState {
    pub(super) decoded: Option<DecodedInput>,
    pub(super) cached_opencl_policy: Option<CachedOpenClPolicy>,
    pub(super) open: Option<(
        LiveSessionKey,
        aexcompat_broker::image_render::InteractiveRenderSession,
    )>,
    pub(super) active_auto_gpu_fallback_reason: Option<String>,
    pub(super) active_auto_gpu_promoted_from: Option<&'static str>,
    /// Counts session opens; each reopen means temporal state restarted.
    pub(super) session_generation: u64,
    /// Unclean close summary of the previous session, surfaced in the next
    /// render report instead of being dropped silently.
    pub(super) pending_close_summary: Option<serde_json::Value>,
}

#[cfg(windows)]
impl LiveSessionState {
    pub(super) fn close_current(&mut self) {
        self.active_auto_gpu_fallback_reason = None;
        self.active_auto_gpu_promoted_from = None;
        if let Some((_, session)) = self.open.take() {
            let summary = session.close();
            if summary.get("session_clean") != Some(&serde_json::json!(true)) {
                self.pending_close_summary = Some(summary);
            }
        }
    }

    fn ensure_opencl_policy(
        &mut self,
        repository: &Path,
        plugin_path: &Path,
        plugin_sha256: &str,
        dependencies: &[aexcompat_broker::secure_image_dispatch::ApprovedImageArtifact],
        dependency_identities: &[String],
    ) -> std::io::Result<&aexcompat_broker::image_render::PreparedGpuRuntimePolicy> {
        let reuse = self.cached_opencl_policy.as_ref().is_some_and(|cached| {
            cached.plugin_sha256 == plugin_sha256
                && cached.dependency_identities == dependency_identities
        });
        if !reuse {
            let policy =
                aexcompat_broker::gpu_runtime_policy_generator::generate_opencl_runtime_policy()?;
            let prepared = aexcompat_broker::image_render::prepare_gpu_runtime_policy(
                repository,
                plugin_path,
                plugin_sha256,
                aexcompat_broker::image_render::RenderGpuBackend::OpenCl,
                policy,
                dependencies.to_vec(),
            )?;
            self.cached_opencl_policy = Some(CachedOpenClPolicy {
                plugin_sha256: plugin_sha256.to_owned(),
                dependency_identities: dependency_identities.to_vec(),
                prepared,
            });
        }
        Ok(&self
            .cached_opencl_policy
            .as_ref()
            .expect("OpenCL policy just cached")
            .prepared)
    }

    fn decode_input(
        &mut self,
        path: &Path,
        verify_content_hash: bool,
    ) -> Result<&mut DecodedInput, String> {
        let metadata = fs::metadata(path).map_err(|error| error.to_string())?;
        let file_size = metadata.len();
        let modified = metadata.modified().ok();
        let metadata_unchanged = !verify_content_hash
            && modified.is_some()
            && self.decoded.as_ref().is_some_and(|cached| {
                cached.path.as_path() == path
                    && cached.file_size == file_size
                    && cached.modified == modified
            });
        if metadata_unchanged {
            return Ok(self.decoded.as_mut().expect("just verified cached"));
        }
        let content_sha256: [u8; 32] = {
            let mut file = fs::File::open(path).map_err(|error| error.to_string())?;
            let mut hasher = Sha256::new();
            let mut buffer = vec![0u8; 1024 * 1024];
            loop {
                let read = file.read(&mut buffer).map_err(|error| error.to_string())?;
                if read == 0 {
                    break;
                }
                hasher.update(&buffer[..read]);
            }
            hasher.finalize().into()
        };
        let stale = !self.decoded.as_ref().is_some_and(|cached| {
            cached.path.as_path() == path && cached.content_sha256 == content_sha256
        });
        if stale {
            let decoded = aexcompat_broker::image_render::decode_bounded_image(path, "input")
                .map_err(|error| error.to_string())?;
            let (width, height) = (decoded.width(), decoded.height());
            self.decoded = Some(DecodedInput {
                path: path.to_path_buf(),
                file_size,
                modified,
                content_sha256,
                width,
                height,
                rgba: std::sync::Arc::new(decoded.into_rgba8().into_raw()),
                scaled_cache: None,
            });
        } else if let Some(cached) = self.decoded.as_mut() {
            cached.file_size = file_size;
            cached.modified = modified;
        }
        Ok(self.decoded.as_mut().expect("just cached"))
    }
}

/// One live render on the session thread: decode (cached), reopen the session
/// when the static key changed, render through the resident worker, and fall
/// back to the one-shot transport when the session infrastructure cannot
/// carry the render (open failure or invalidation), mirroring the broker's
/// length-1 wrapper fallback policy.
#[cfg(windows)]
pub(super) fn live_render(
    state: &mut LiveSessionState,
    request: &LiveRenderRequest,
) -> Result<(String, Option<PathBuf>, Option<eframe::egui::ColorImage>), String> {
    use aexcompat_broker::image_render::{
        InteractiveRenderSession, InteractiveSessionOpen, RenderGpuBackend, RenderPixelFormat,
    };

    let effective_divisor = if request.write_output_png {
        1
    } else {
        request.preview_downsample.clamp(1, 4)
    };
    let (width, height, rgba, input_content_sha256) = {
        let decoded = state.decode_input(&request.input_path, request.write_output_png)?;
        let sha = decoded.content_sha256;
        let (w, h, buf) = decoded.rgba_for_divisor(effective_divisor);
        (w, h, buf, sha)
    };
    let dependency_identities: Vec<String> = request
        .dependencies
        .iter()
        .map(|artifact| {
            let basename = artifact
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let hash: String = artifact
                .expected_sha256
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            format!("{basename}:{}:{hash}", artifact.expected_size)
        })
        .collect();
    let key = LiveSessionKey {
        plugin_sha256: request.plugin_sha256.clone(),
        input_content_sha256,
        dependency_identities: dependency_identities.clone(),
        dependency_search_dirs: request.dependency_search_dirs.clone(),
        parameter_signature: parameter_structure_signature(&request.parameters),
        selection: request.selection,
        width,
        height,
        pixel_format: request.pixel_format,
        gpu_backend: request.gpu_backend,
        auto_opencl: request.auto_opencl,
        time_step: request.timing.time_step,
        total_time: request.timing.total_time,
        time_scale: request.timing.time_scale,
    };
    if state
        .open
        .as_ref()
        .is_some_and(|(open_key, _)| *open_key != key)
    {
        state.close_current();
    }
    let wants_opencl = request.selection.path.is_smart()
        && (request.gpu_backend == RenderGpuBackend::OpenCl || request.auto_opencl);
    let one_shot = |reason: String| -> Result<
        (String, Option<PathBuf>, Option<eframe::egui::ColorImage>),
        String,
    > {
        let mut report =
                crate::worker_backend::render_experimental_image_with_approved_dependencies_and_search_dirs(
                    &request.repository,
                    &request.plugin_path,
                    &request.plugin_sha256,
                    &request.input_path,
                    &request.output,
                    &request.parameters,
                    request.timing,
                    request.selection.path.is_smart(),
                    request.pixel_format,
                    None,
                    None,
                    RenderGpuBackend::Cpu,
                    request.dependencies.clone(),
                    request.dependency_search_dirs.clone(),
                    false,
                )
                .map_err(|error| {
                    interactive_selection_failure(
                        request.selection,
                        format!("{error} (after resident session fallback: {reason})"),
                    )
                })?;
        aexcompat_broker::image_render::annotate_interactive_selection(
            &mut report,
            request.selection,
        );
        report["resident_session_fallback"] = serde_json::json!(reason);
        let body = serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?;
        Ok((body, Some(request.output.clone()), None))
    };
    if state.open.is_none() {
        // Per-frame watchdog deadline for resident-session renders: the same
        // AEXCOMPAT_FRAME_DEADLINE_MS-resolved value the broker's interactive
        // one-shot path uses (issue #1769). A malformed value fails the render
        // instead of falling back to the default.
        let timeout_ms = aexcompat_broker::image_render::interactive_frame_deadline_ms()
            .map_err(|error| error.to_string())?;
        let make_open_request = |pixel_format| InteractiveSessionOpen {
            repository: &request.repository,
            plugin_id: "experimental",
            plugin_path: &request.plugin_path,
            plugin_sha256: &request.plugin_sha256,
            parameters: (!request.parameters.is_empty()).then_some(request.parameters.as_slice()),
            selection: request.selection,
            dependencies: request.dependencies.clone(),
            dependency_search_dirs: request.dependency_search_dirs.clone(),
            width,
            height,
            pixel_format,
            time_step: request.timing.time_step,
            total_time: request.timing.total_time,
            time_scale: request.timing.time_scale,
            timeout_ms,
        };
        let opened: std::io::Result<InteractiveRenderSession> = if wants_opencl {
            let opencl_result = state
                .ensure_opencl_policy(
                    &request.repository,
                    &request.plugin_path,
                    &request.plugin_sha256,
                    &request.dependencies,
                    &dependency_identities,
                )
                .and_then(|prepared| {
                    InteractiveRenderSession::open_still_with_gpu(
                        make_open_request(RenderPixelFormat::Argb32f),
                        &rgba,
                        RenderGpuBackend::OpenCl,
                        Some(prepared.as_input()),
                    )
                });
            match opencl_result {
                Ok(session) => {
                    state.active_auto_gpu_fallback_reason = None;
                    state.active_auto_gpu_promoted_from = if request.auto_opencl {
                        match request.pixel_format {
                            RenderPixelFormat::Argb8 => Some("argb8"),
                            RenderPixelFormat::Argb16 => Some("argb16"),
                            RenderPixelFormat::Argb32f => None,
                        }
                    } else {
                        None
                    };
                    Ok(session)
                }
                Err(opencl_error)
                    if request.auto_opencl
                        && super::app::should_fallback_auto_opencl_error(&opencl_error) =>
                {
                    state.active_auto_gpu_fallback_reason = Some(opencl_error.to_string());
                    state.active_auto_gpu_promoted_from = None;
                    InteractiveRenderSession::open_still_with_gpu(
                        make_open_request(request.pixel_format),
                        &rgba,
                        RenderGpuBackend::Cpu,
                        None,
                    )
                    .map_err(|cpu_error| {
                        std::io::Error::new(
                            cpu_error.kind(),
                            format!("{cpu_error} (after auto-OpenCL fallback: {opencl_error})"),
                        )
                    })
                }
                Err(opencl_error) => {
                    // Explicit OpenCL or non-fallbackable auto-OpenCL error fails closed.
                    return Err(interactive_selection_failure(
                        request.selection,
                        opencl_error.to_string(),
                    ));
                }
            }
        } else {
            state.active_auto_gpu_fallback_reason = None;
            state.active_auto_gpu_promoted_from = None;
            InteractiveRenderSession::open_still(make_open_request(request.pixel_format), &rgba)
        };
        match opened {
            Ok(session) => {
                state.session_generation += 1;
                state.open = Some((key.clone(), session));
            }
            Err(error) => return one_shot(format!("session open failed: {error}")),
        }
    }
    let (_, session) = state.open.as_mut().expect("session just ensured");
    let parameters = (!request.parameters.is_empty()).then_some(request.parameters.as_slice());
    let output_path = request.write_output_png.then_some(request.output.as_path());
    match session.render_preview(&rgba, request.timing.current_time, parameters, output_path) {
        Ok(rendered) => {
            let mut report = rendered.report;
            report["resident_session"]["session_generation"] =
                serde_json::json!(state.session_generation);
            if let Some(promoted) = state.active_auto_gpu_promoted_from
                && let Some(object) = report.as_object_mut()
            {
                object.insert(
                    "auto_gpu_promoted_from_pixel_format".into(),
                    serde_json::json!(promoted),
                );
            }
            if let Some(reason) = state.active_auto_gpu_fallback_reason.as_ref()
                && let Some(object) = report.as_object_mut()
            {
                object.insert("auto_gpu_fallback_reason".into(), serde_json::json!(reason));
            }
            if let Some(summary) = state.pending_close_summary.take() {
                report["previous_session_close"] = summary;
            }
            let passed = report.get("passed") == Some(&serde_json::json!(true));
            let body = serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?;
            if passed {
                let preview_image = rendered.preview_rgba8.map(|(w, h, pixels)| {
                    eframe::egui::ColorImage::from_rgba_unmultiplied(
                        [w as usize, h as usize],
                        &pixels,
                    )
                });
                let published_output = request.write_output_png.then(|| request.output.clone());
                Ok((body, published_output, preview_image))
            } else if request.auto_opencl
                && state.active_auto_gpu_fallback_reason.is_none()
                && report["resident_session"]["frame_index"] == serde_json::json!(0)
            {
                // Frame 0 on an auto-promoted OpenCL session failed at the plug-in/GPU
                // layer; close the GPU session and retry once on CPU so non-OpenCL
                // plug-ins degrade cleanly.
                state.close_current();
                let cpu_request = LiveRenderRequest {
                    repository: request.repository.clone(),
                    plugin_path: request.plugin_path.clone(),
                    plugin_sha256: request.plugin_sha256.clone(),
                    dependencies: request.dependencies.clone(),
                    dependency_search_dirs: request.dependency_search_dirs.clone(),
                    parameters: request.parameters.clone(),
                    selection: request.selection,
                    input_path: request.input_path.clone(),
                    timing: request.timing,
                    pixel_format: request.pixel_format,
                    gpu_backend: RenderGpuBackend::Cpu,
                    auto_opencl: false,
                    output: request.output.clone(),
                    write_output_png: request.write_output_png,
                    preview_downsample: request.preview_downsample,
                    respond: request.respond.clone(),
                    identity: request.identity.clone(),
                    diagnostic_eligible: request.diagnostic_eligible,
                };
                let (mut cpu_body, cpu_output, cpu_preview) = live_render(state, &cpu_request)?;
                let reason = "auto-OpenCL frame 0 failed; retried on CPU";
                if let Some((open_key, _)) = state.open.as_mut() {
                    *open_key = key;
                }
                state.active_auto_gpu_fallback_reason = Some(reason.into());
                if let Ok(mut cpu_report) = serde_json::from_str::<serde_json::Value>(&cpu_body)
                    && let Some(object) = cpu_report.as_object_mut()
                {
                    object.insert("auto_gpu_fallback_reason".into(), serde_json::json!(reason));
                    if let Ok(pretty) = serde_json::to_string_pretty(&cpu_report) {
                        cpu_body = pretty;
                    }
                }
                Ok((cpu_body, cpu_output, cpu_preview))
            } else {
                // Frame-local compatibility error: the session stays open and
                // the failure reports like a one-shot render failure.
                Err(interactive_selection_failure(request.selection, body))
            }
        }
        Err(error) => {
            let invalidation = state
                .open
                .as_ref()
                .and_then(|(_, session)| session.invalidation_reason());
            if invalidation == Some("frame_deadline") {
                // The one-shot route runs the same frame under the same
                // deadline, so retrying there would only wait it out a second
                // time (issue #1769).
                state.close_current();
                Err(interactive_selection_failure(
                    request.selection,
                    format!("session invalidated: {error}"),
                ))
            } else if invalidation.is_some() && !wants_opencl {
                state.close_current();
                one_shot(format!("session invalidated: {error}"))
            } else if invalidation.is_some() && request.auto_opencl {
                state.close_current();
                one_shot(format!("OpenCL session invalidated: {error}"))
            } else if invalidation.is_some() {
                state.close_current();
                Err(interactive_selection_failure(
                    request.selection,
                    format!("OpenCL session invalidated: {error}"),
                ))
            } else {
                // Rejected request (bad timing or parameter set); the session
                // itself is still usable for the next render.
                Err(interactive_selection_failure(
                    request.selection,
                    format!("resident session rejected the render: {error}"),
                ))
            }
        }
    }
}

pub(super) fn interactive_selection_failure(
    selection: aexcompat_broker::image_render::InteractiveSessionSelection,
    error: String,
) -> String {
    serde_json::to_string_pretty(&serde_json::json!({
        "schema_version": 1,
        "stage": "interactive_image_render",
        "passed": false,
        "error": error,
        "render_path": selection.path.report_name(),
        "smart_capability_source": selection.source.report_name(),
        "smart_capability_identity": selection.capability_identity,
        "smart_capability_version": selection.capability_version,
    }))
    .unwrap_or_else(|error| format!("interactive render failed: {error}"))
}

#[cfg(windows)]
pub(super) fn spawn_live_session_thread(receiver: mpsc::Receiver<LiveCommand>) {
    thread::spawn(move || {
        let mut state = LiveSessionState {
            decoded: None,
            cached_opencl_policy: None,
            open: None,
            active_auto_gpu_fallback_reason: None,
            active_auto_gpu_promoted_from: None,
            session_generation: 0,
            pending_close_summary: None,
        };
        loop {
            match receiver.recv() {
                Ok(LiveCommand::Render(request)) => {
                    let outcome = live_render(&mut state, &request);
                    let (success, body, output, preview_image) = match outcome {
                        Ok((body, output, preview_image)) => (true, body, output, preview_image),
                        Err(body) => (false, body, None, None),
                    };
                    let _ = request.respond.send(TaskResult {
                        success,
                        body,
                        output,
                        preview_image,
                        identity: Some(request.identity.clone()),
                        operation: Some("render_image".into()),
                        diagnostic_eligible: request.diagnostic_eligible,
                    });
                }
                Ok(LiveCommand::Close) => state.close_current(),
                // The app dropped the handle: close the worker and exit.
                Err(_) => {
                    state.close_current();
                    return;
                }
            }
        }
    });
}

#[cfg(test)]
mod downsample_tests {
    use super::downsample_rgba_box;

    #[test]
    fn downsample_rgba_box_averages_2x2_and_4x4_blocks_and_preserves_small_images() {
        // 4x4 image with 4 distinct 2x2 quadrants
        let mut src = vec![0u8; 4 * 4 * 4];
        for y in 0..4 {
            for x in 0..4 {
                let offset = (y * 4 + x) * 4;
                let v = if y < 2 && x < 2 {
                    40
                } else if y < 2 {
                    120
                } else if x < 2 {
                    200
                } else {
                    240
                };
                src[offset..offset + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let (w2, h2, half) = downsample_rgba_box(&src, 4, 4, 2);
        assert_eq!((w2, h2), (2, 2));
        assert_eq!(&half[0..4], &[40, 40, 40, 255]);
        assert_eq!(&half[4..8], &[120, 120, 120, 255]);
        assert_eq!(&half[8..12], &[200, 200, 200, 255]);
        assert_eq!(&half[12..16], &[240, 240, 240, 255]);

        // 8x8 uniform 100 -> 2x2 uniform 100 at 1/4
        let uniform = vec![100u8; 8 * 8 * 4];
        let (w4, h4, quarter) = downsample_rgba_box(&uniform, 8, 8, 4);
        assert_eq!((w4, h4), (2, 2));
        assert!(quarter.iter().all(|&b| b == 100));

        // Too small for divisor -> unchanged
        let tiny = vec![50u8; 3 * 3 * 4];
        let (wt, ht, out) = downsample_rgba_box(&tiny, 3, 3, 2);
        assert_eq!((wt, ht), (3, 3));
        assert_eq!(out, tiny);
    }
}
