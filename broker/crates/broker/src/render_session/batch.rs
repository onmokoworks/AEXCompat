//! Bounded video-batch request parsing and rendering.

use super::protocol::{FrameStatus, SessionLayer, SessionOpenRequest, invalid};
use super::session::RenderSession;
use crate::image_render::{
    InteractiveParameter, ParameterAnimation, RenderGpuBackend, RenderPixelFormat,
    decode_bounded_image, native_rgba_to_preview,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_BATCH_FRAMES: usize = 10_000;
const MAX_REQUEST_BYTES: u64 = crate::parameter_limits::MAX_PARAMETER_DOCUMENT_BYTES as u64;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VideoBatchRequest {
    schema_version: u32,
    plugin: String,
    input_frames: Vec<String>,
    output_directory: String,
    /// The same optional bounded camera snapshot used by GUI render requests.
    #[serde(default)]
    active_camera: Option<crate::render_request::ActiveCamera>,
    #[serde(default)]
    scene_layers: Vec<crate::render_request::SceneLayer>,
    #[serde(default)]
    pixel_format: RenderPixelFormat,
    #[serde(default = "default_time_scale")]
    time_scale: u32,
    #[serde(default = "default_time_step")]
    time_step: i32,
    #[serde(default)]
    frame_deadline_ms: Option<u64>,
    /// Frame-local errors abort the batch by default (protocol §4.3); opting
    /// in records the error and keeps rendering the remaining frames.
    #[serde(default)]
    continue_on_frame_error: bool,
    /// Interactive parameter declarations, required to bind
    /// `parameter_animation` slots (issue #132).
    #[serde(default)]
    parameters: Vec<InteractiveParameter>,
    /// Timeline evaluated by the worker at each frame's current_time.
    #[serde(default)]
    parameter_animation: Vec<ParameterAnimation>,
    /// Absolute path to an external aux channel manifest
    /// (`--aux-manifest-v1`).
    #[serde(default)]
    aux_manifest: Option<String>,
    /// Absolute path to an existing directory receiving world snapshots
    /// (`--dump-worlds-v1`).
    #[serde(default)]
    world_dump_dir: Option<String>,
    /// Enables the worker's per-output checksum detail records.
    #[serde(default)]
    output_checksum_detail: bool,
    /// Alpha-as-coverage parameter slots (`--alpha-as-coverage-v1`), issue #98
    /// W1-4c. Published once at launch and read on every frame.
    #[serde(default)]
    alpha_as_coverage_params: Vec<u32>,
    /// Runs the batch through a SmartFX session (protocol v1.1).
    #[serde(default)]
    smart: bool,
    /// GPU backend for smart ARGB32f batches. The batch CLI carries no
    /// runtime module policy, so `auto` degrades to the CPU command at open
    /// and the explicit GPU backends fail closed there.
    #[serde(default)]
    gpu_backend: RenderGpuBackend,
}

fn default_time_scale() -> u32 {
    30
}

fn default_time_step() -> i32 {
    1
}

/// Batch video render CLI: renders a PNG frame sequence through one resident
/// render session and writes a JSON report. Returns whether the whole batch
/// passed. This is the default (crash-containment) tier: the plug-in hash is
/// recorded and binds the observation, and no receipt or allowlist applies.
pub fn run_video_batch(
    repository: &Path,
    request_path: &Path,
    output_path: &Path,
    // Per-launch environment for the session this batch opens (issue #910).
    // The CLI passes the default; a test drives the fixture worker through it
    // without touching the broker process environment.
    launch_environment: &crate::secure_launch::LaunchEnvironment,
) -> io::Result<bool> {
    let metadata = fs::metadata(request_path)?;
    if metadata.len() > MAX_REQUEST_BYTES {
        return Err(invalid(
            "batch request document exceeds parameter document size limit",
        ));
    }
    let request: VideoBatchRequest = serde_json::from_slice(&fs::read(request_path)?)
        .map_err(|error| invalid(format!("batch request is invalid: {error}")))?;
    if request.schema_version != 1 {
        return Err(invalid("batch request schema_version must be 1"));
    }
    if request.input_frames.is_empty() || request.input_frames.len() > MAX_BATCH_FRAMES {
        return Err(invalid("batch requires 1..=10000 input frames"));
    }
    let frame_count = request.input_frames.len();
    let camera_trailer = crate::render_request::encode_scene_snapshot(
        &request.scene_layers,
        request.active_camera.as_ref(),
    )?;
    let total_time = i32::try_from(frame_count)
        .ok()
        .and_then(|count| count.checked_mul(request.time_step))
        .filter(|total| *total > 0)
        .ok_or_else(|| invalid("batch total time overflows"))?;
    // A request without its own deadline takes the process-wide interactive
    // one, so AEXCOMPAT_FRAME_DEADLINE_MS widens a batch the same way it
    // widens the harness (issue #1769).
    let frame_deadline = Duration::from_millis(
        match request.frame_deadline_ms {
            Some(ms) => ms,
            None => crate::image_render::interactive_frame_deadline_ms()?,
        }
        .clamp(
            crate::image_render::MIN_FRAME_DEADLINE_MS,
            crate::image_render::MAX_FRAME_DEADLINE_MS,
        ),
    );

    let plugin_path = PathBuf::from(&request.plugin);
    if plugin_path.parent().is_none() {
        return Err(invalid("batch plugin path has no parent directory"));
    }
    let plugin_bytes = fs::read(&plugin_path)?;
    if plugin_bytes.is_empty() {
        return Err(invalid("plugin file is empty"));
    }
    let plugin_sha256 = format!("{:x}", Sha256::digest(&plugin_bytes));
    drop(plugin_bytes);

    let output_directory = PathBuf::from(&request.output_directory);
    fs::create_dir_all(&output_directory)?;

    let first = decode_bounded_image(Path::new(&request.input_frames[0]), "input")?;
    let (width, height) = (first.width(), first.height());
    drop(first);

    // A layer parameter's path is not part of the scalar parameter payload.
    // Decode it once at session open and carry its pixels through the same
    // inherited-handle transport used by one-shot renders. Otherwise the
    // worker sees a declared but empty layer for every frame.
    let selected_layers = request
        .parameters
        .iter()
        .filter(|parameter| parameter.kind == "layer" && parameter.layer_path.is_some())
        .collect::<Vec<_>>();
    if selected_layers.len() > 8 {
        return Err(invalid("secondary layer count exceeds the transport limit"));
    }
    let mut layers = Vec::with_capacity(selected_layers.len());
    for parameter in selected_layers {
        let path = parameter
            .layer_path
            .as_ref()
            .expect("selected layer has a path");
        let decoded = decode_bounded_image(path, "secondary")?;
        layers.push(SessionLayer {
            slot: parameter.slot,
            width: decoded.width(),
            height: decoded.height(),
            rgba: decoded.into_rgba8().into_raw(),
            timed: None,
            dynamic: false,
        });
    }

    let mut session = RenderSession::open(SessionOpenRequest {
        repository,
        plugin_path: &plugin_path,
        plugin_sha256: &plugin_sha256,
        parameters: (!request.parameters.is_empty()).then_some(request.parameters.as_slice()),
        payload_override: None,
        parameter_animation: (!request.parameter_animation.is_empty())
            .then_some(request.parameter_animation.as_slice()),
        aux_manifest: request.aux_manifest.as_deref().map(Path::new),
        world_dump_dir: request.world_dump_dir.as_deref().map(Path::new),
        output_checksum_detail: request.output_checksum_detail,
        mask_trailer: None,
        spatial_trailer: None,
        camera_trailer,
        render_environment_trailer: None,
        audio_trailer: None,
        alpha_as_coverage_params: &request.alpha_as_coverage_params,
        // The video-batch entry does not apply conformance render settings.
        conformance_render_settings: None,
        layers: &layers,
        dependencies: Vec::new(),
        companions: Vec::new(),
        dependency_search_dirs: crate::after_effects_install::in_place_dependency_search_dirs(
            &plugin_path,
        ),
        width,
        height,
        pixel_format: request.pixel_format,
        time_step: request.time_step,
        total_time,
        time_scale: request.time_scale,
        frame_deadline,
        smart: request.smart,
        gpu_backend: request.gpu_backend,
        gpu_runtime_policy: None,
        launch_environment: launch_environment.clone(),
    })?;

    let raw_extension = request.pixel_format.raw_extension();
    let mut frames = Vec::with_capacity(frame_count);
    let mut aborted = false;
    for (index, input_frame) in request.input_frames.iter().enumerate() {
        let frame_index = index as u32;
        let frame_time = frame_index as i32 * request.time_step;
        let frame_entry = (|| -> io::Result<Value> {
            let decoded = decode_bounded_image(Path::new(input_frame), "input")?;
            if decoded.width() != width || decoded.height() != height {
                return Err(invalid(format!(
                    "frame {frame_index} dimensions differ from the first frame"
                )));
            }
            let rgba = decoded.into_rgba8().into_raw();
            let outcome = session.render_frame(frame_index, frame_time, &rgba)?;
            match outcome.status {
                FrameStatus::Rendered {
                    pixels,
                    width: frame_width,
                    height: frame_height,
                    ..
                } if frame_width == 0 && frame_height == 0 => {
                    // A legally empty SmartFX result (#278): the frame rendered
                    // no pixels, so there is no PNG or raw sidecar to write (a 0x0
                    // image cannot be represented). Report a legal empty frame,
                    // mirroring the one-shot empty-result contract, instead of
                    // aborting the batch on a zero-dimension image.
                    debug_assert!(pixels.is_empty());
                    // The non-empty arm refuses to overwrite an existing frame so
                    // a reused output directory cannot mix runs. Enforce the same
                    // fresh-output contract here: a stale frame-*.png (or its raw
                    // sidecar) left from a previous run at this index would keep
                    // old pixels on disk while the report says output_png: null,
                    // so a directory glob would ingest the wrong frame. Reject it.
                    let output_png = output_directory.join(format!("frame-{frame_index:06}.png"));
                    if output_png.exists() {
                        return Err(invalid("output frame already exists"));
                    }
                    if let Some(extension) = raw_extension {
                        if output_png.with_extension(extension).exists() {
                            return Err(invalid("output frame raw sidecar already exists"));
                        }
                    }
                    Ok(json!({
                        "frame_index": frame_index,
                        "status": "ok",
                        // A batch render writes frames to disk, so its
                        // manifest keeps a content hash for consumers that
                        // compare or de-duplicate them. It is computed once
                        // here from bytes the broker already holds, not on the
                        // interactive hot path (issue #690).
                        "checksum": format!("{:x}", Sha256::digest(&pixels)),
                        "width": 0,
                        "height": 0,
                        "empty_result": true,
                        "output_png": Value::Null,
                    }))
                }
                FrameStatus::Rendered {
                    pixels,
                    width: frame_width,
                    height: frame_height,
                    ..
                } => {
                    let output_png = output_directory.join(format!("frame-{frame_index:06}.png"));
                    let preview = native_rgba_to_preview(&pixels, request.pixel_format)?;
                    // Use the frame's actual (possibly shrunk) dimensions (#261).
                    let image = image::RgbaImage::from_raw(frame_width, frame_height, preview)
                        .ok_or_else(|| invalid("output dimensions are invalid"))?;
                    if output_png.exists() {
                        return Err(invalid("output frame already exists"));
                    }
                    image
                        .save_with_format(&output_png, image::ImageFormat::Png)
                        .map_err(|error| invalid(format!("output PNG save failed: {error}")))?;
                    if let Some(extension) = raw_extension {
                        let raw_path = output_png.with_extension(extension);
                        OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .open(&raw_path)?
                            .write_all(&pixels)?;
                    }
                    Ok(json!({
                        "frame_index": frame_index,
                        "status": "ok",
                        // A batch render writes frames to disk, so its
                        // manifest keeps a content hash for consumers that
                        // compare or de-duplicate them. It is computed once
                        // here from bytes the broker already holds, not on the
                        // interactive hot path (issue #690).
                        "checksum": format!("{:x}", Sha256::digest(&pixels)),
                        // The frame's actual (possibly shrunk) dimensions, so a
                        // consumer reading the raw sidecar interprets it with the
                        // right geometry instead of the input dimensions (#261).
                        "width": frame_width,
                        "height": frame_height,
                        "output_png": output_png.file_name().and_then(|name| name.to_str()),
                    }))
                }
                FrameStatus::FrameError {
                    render_error,
                    missing_dependency,
                    return_message,
                    selector_crash,
                } => Ok(json!({
                    "frame_index": frame_index,
                    "status": "error",
                    "render_error": render_error,
                    "missing_dependency": missing_dependency,
                    "return_message": return_message,
                    "selector_crash": selector_crash,
                })),
                FrameStatus::SmartOutputUntouched => Ok(json!({
                    "frame_index": frame_index,
                    "status": "error",
                    "render_error": -6,
                    "host_failure_reason": "smart_output_untouched",
                })),
            }
        })();
        match frame_entry {
            Ok(entry) => {
                let frame_errored = entry["status"] == json!("error");
                frames.push(entry);
                if frame_errored && !request.continue_on_frame_error {
                    aborted = true;
                    break;
                }
            }
            Err(error) => {
                frames.push(json!({
                    "frame_index": frame_index,
                    "status": "failed",
                    "error": error.to_string(),
                }));
                aborted = true;
                break;
            }
        }
    }

    let close = session.close();
    let frames_ok = frames
        .iter()
        .filter(|frame| frame["status"] == json!("ok"))
        .count();
    let passed = !aborted
        && frames_ok == frame_count
        && close["session_clean"] == json!(true)
        && close["invalidated"] == json!(false);
    let report = json!({
        "schema_version": 1,
        "stage": "render_video_batch",
        "plugin_sha256": plugin_sha256,
        "render_path": if request.smart { "smart" } else { "classic" },
        "pixel_format": request.pixel_format.report_name(),
        "width": width,
        "height": height,
        "frame_count": frame_count,
        "frames_ok": frames_ok,
        "aborted": aborted,
        "frames": frames,
        "session": close,
        "passed": passed,
    });
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output_path)?;
    output.write_all(serde_json::to_string_pretty(&report)?.as_bytes())?;
    Ok(passed)
}
