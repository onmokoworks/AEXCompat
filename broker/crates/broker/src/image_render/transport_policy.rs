use super::RenderPixelFormat;
#[cfg(windows)]
use super::declarative_fixture::fixture_render_settings_override;
use super::types_and_transport::{
    GpuRuntimePolicyInput, RenderGpuBackend, invalid, runtime_backend,
};
use crate::runtime_module_authorization::prepare_runtime_authorization_transport;
use crate::runtime_module_policy::{
    RuntimeModulePolicy, WorkerModuleValidation, authenticate_gpu_worker_report,
};
use crate::secure_image_dispatch::{
    ApprovedImageArtifact, SecureImageDispatch, WorkerKind, dispatch_secure_image,
};
use serde_json::Value;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub(crate) const MAX_DIMENSION: u32 = 4096;
pub(crate) const MAX_PIXELS: u64 = 16_777_216;
pub(crate) const INTERACTIVE_RENDER_TIMEOUT_MS: u64 = 30_000;
/// Overrides the interactive frame deadline for one process (issue #1769):
/// a plug-in whose first frame legitimately outlasts 30 s otherwise has no
/// interactive route at all. The deadline is not part of the execution
/// floor, so widening it leaves crash containment unchanged.
pub const FRAME_DEADLINE_ENV: &str = "AEXCOMPAT_FRAME_DEADLINE_MS";
/// The accepted override range. The batch request's own `frame_deadline_ms`
/// is clamped into the same range rather than rejected.
pub const MIN_FRAME_DEADLINE_MS: u64 = 1_000;
pub const MAX_FRAME_DEADLINE_MS: u64 = 600_000;

/// The interactive frame deadline in milliseconds: [`FRAME_DEADLINE_ENV`]
/// when it is set, otherwise the 30 s default. A value that is not a whole
/// number of milliseconds inside the accepted range is an error rather than a
/// silent fallback, so a typo cannot quietly reinstate the default.
pub fn interactive_frame_deadline_ms() -> io::Result<u64> {
    parse_frame_deadline_ms(std::env::var_os(FRAME_DEADLINE_ENV).as_deref())
}

pub(super) fn parse_frame_deadline_ms(value: Option<&std::ffi::OsStr>) -> io::Result<u64> {
    let Some(value) = value else {
        return Ok(INTERACTIVE_RENDER_TIMEOUT_MS);
    };
    value
        .to_str()
        .and_then(|text| text.parse::<u64>().ok())
        .filter(|ms| (MIN_FRAME_DEADLINE_MS..=MAX_FRAME_DEADLINE_MS).contains(ms))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{FRAME_DEADLINE_ENV} must be a whole number of milliseconds from \
                     {MIN_FRAME_DEADLINE_MS} to {MAX_FRAME_DEADLINE_MS}"
                ),
            )
        })
}

const STALE_IMAGE_TRANSPORT_AGE: Duration = Duration::from_secs(15 * 60);
const CONFORMANCE_RENDER_SETTINGS_ENV: &str = "AEXCOMPAT_CONFORMANCE_RENDER_SETTINGS";

#[cfg(windows)]
pub(super) fn conformance_render_settings_transport() -> io::Result<Option<String>> {
    let encoded = if let Some(value) = fixture_render_settings_override() {
        value
    } else if let Ok(value) = std::env::var(CONFORMANCE_RENDER_SETTINGS_ENV) {
        value
    } else {
        return Ok(None);
    };
    let fields = encoded.split('|').collect::<Vec<_>>();
    if fields.len() != 6
        || fields[0] != "v1"
        || !matches!(fields[1], "straight" | "premultiplied" | "opaque")
        || fields[2] != "0"
        || fields[3] != "-"
        || fields[4] != "0"
        || !matches!(fields[5], "AEXCompat CPU" | "software")
        || encoded.bytes().any(|byte| byte < 0x20)
    {
        return Err(invalid(
            "unsupported or malformed conformance render settings",
        ));
    }
    Ok(Some(encoded))
}

pub(super) fn apply_conformance_premultiplication(rgba: &mut [u8], mode: &str) {
    if mode == "straight" {
        return;
    }
    for pixel in rgba.chunks_exact_mut(4) {
        if mode == "premultiplied" {
            let alpha = u16::from(pixel[3]);
            for channel in &mut pixel[..3] {
                *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
            }
        } else if mode == "opaque" {
            pixel[3] = 255;
        }
    }
}

/// PF_OutFlag2_SUPPORTS_SMART_RENDER in the out_flags2 word the plug-in
/// advertises from PF_Cmd_GLOBAL_SETUP.
pub const PF_OUTFLAG2_SUPPORTS_SMART_RENDER: u64 = 1 << 10;

/// A plug-in that advertises SUPPORTS_SMART_RENDER expects the SmartFX
/// selector sequence; After Effects always prefers it over Classic RENDER,
/// so hosts can use this as the default render path (issue #105).
pub fn smart_render_advertised(out_flags2: u64) -> bool {
    out_flags2 & PF_OUTFLAG2_SUPPORTS_SMART_RENDER != 0
}

// #816 made a non-empty search root set part of the in-place protocol. Use the
// same AE Support Files default as other in-place entry points (#1641).
pub(super) fn search_root(plugin_path: &Path) -> io::Result<Vec<std::path::PathBuf>> {
    plugin_path
        .parent()
        .ok_or_else(|| invalid("plugin path has no parent directory to search for dependencies"))?;
    Ok(crate::after_effects_install::in_place_dependency_search_dirs(plugin_path))
}

pub(super) fn dispatch_approved_image(
    repository: &Path,
    worker_kind: WorkerKind,
    plugin_path: &Path,
    approved_sha256: &str,
    args_before_plugin: &[String],
    args_after_plugin: &[String],
    timeout: Option<Duration>,
) -> io::Result<crate::secure_launch::SecureLaunchResult> {
    dispatch_secure_image(SecureImageDispatch {
        repository,
        worker_kind,
        plugin: ApprovedImageArtifact {
            path: plugin_path.to_path_buf(),
            expected_sha256: decode_sha256_hex(approved_sha256)?,
            expected_size: fs::metadata(plugin_path)?.len(),
        },
        // Session approval currently covers only the selected plugin image.
        dependencies: vec![],
        dependency_search_dirs: search_root(plugin_path)?,
        args_before_plugin,
        args_after_plugin,
        timeout,
        launch_environment: Default::default(),
    })
}

fn dispatch_approved_image_with_dependencies(
    repository: &Path,
    worker_kind: WorkerKind,
    plugin_path: &Path,
    approved_sha256: &str,
    dependencies: Vec<ApprovedImageArtifact>,
    args_before_plugin: &[String],
    args_after_plugin: &[String],
    timeout: Option<Duration>,
) -> io::Result<crate::secure_launch::SecureLaunchResult> {
    let mut dependency_search_dirs = search_root(plugin_path)?;
    for dependency in &dependencies {
        let parent = dependency
            .path
            .parent()
            .ok_or_else(|| invalid("approved dependency has no parent directory"))?
            .to_path_buf();
        if !dependency_search_dirs.contains(&parent) {
            dependency_search_dirs.push(parent);
        }
    }
    dispatch_secure_image(SecureImageDispatch {
        repository,
        worker_kind,
        plugin: ApprovedImageArtifact {
            path: plugin_path.to_path_buf(),
            expected_sha256: decode_sha256_hex(approved_sha256)?,
            expected_size: fs::metadata(plugin_path)?.len(),
        },
        dependencies: vec![],
        dependency_search_dirs,
        args_before_plugin,
        args_after_plugin,
        timeout,
        launch_environment: Default::default(),
    })
}

/// A broker-owned GPU runtime-module policy assembled by a preflight worker run
/// (#290). Owns everything a GPU single-image render borrows as a
/// [`GpuRuntimePolicyInput`]: the authenticated policy, the classified module
/// report the preflight worker emitted, the per-render session identity, and the
/// canonical System32 path.
///
/// The sealed and trusted module tables are intentionally empty. The report only
/// classifies the authorized GPU runtime modules (`policy`), which live at stable
/// System32 / driver-store paths the render-time re-authentication can resolve
/// and re-hash. The plug-in and worker load through the sealed load tree and the
/// trusted worker stage under ephemeral, per-dispatch temp paths, so reporting
/// them would fail re-authentication once those directories are gone; the
/// always-on DLL-load module audit covers them instead.
pub struct PreparedGpuRuntimePolicy {
    policy: RuntimeModulePolicy,
    module_report_json: Vec<u8>,
    session_identity: [u8; 32],
    system32: PathBuf,
}

impl PreparedGpuRuntimePolicy {
    /// The classified GPU module report the preflight worker emitted, as UTF-8
    /// JSON. Exposed for diagnostics and the A/B gate; the render path uses
    /// [`Self::as_input`] instead.
    pub fn report_json(&self) -> &str {
        std::str::from_utf8(&self.module_report_json).unwrap_or_default()
    }

    /// Borrows the owned fields as the input the render path authenticates and
    /// dispatches with. Safe to call for each render on the same session.
    pub fn as_input(&self) -> GpuRuntimePolicyInput<'_> {
        GpuRuntimePolicyInput {
            policy: &self.policy,
            module_report_json: &self.module_report_json,
            session_identity: self.session_identity,
            sealed_modules: &[],
            trusted_modules: &[],
            system32: &self.system32,
        }
    }
}

fn canonical_system32() -> io::Result<PathBuf> {
    let root = std::env::var_os("SystemRoot")
        .ok_or_else(|| invalid("the SystemRoot environment variable is not set"))?;
    fs::canonicalize(PathBuf::from(root).join("System32"))
}

/// Runs the GPU module-audit preflight worker under `policy` and assembles the
/// authenticated [`PreparedGpuRuntimePolicy`] a GPU single-image render borrows
/// (#290). The preflight authorizes the policy's GPU runtime modules for
/// `gpu_backend`, loads them, and emits the classified report; the report is
/// authenticated here (fail-fast) and again at render dispatch.
///
/// `policy` must already be parsed and validated (see
/// [`crate::runtime_module_policy::parse_and_validate`]). An explicit CPU backend
/// is rejected: only a GPU backend has a runtime module policy.
///
/// `dependencies` must be the same approved dependency artifacts the render will
/// dispatch with. The preflight loads the staged plug-in natively, so a plug-in
/// that imports an approved helper DLL fails the preflight unless that DLL is
/// sealed next to it here too (#301 review).
pub fn prepare_gpu_runtime_policy(
    repository: &Path,
    plugin_path: &Path,
    approved_sha256: &str,
    gpu_backend: RenderGpuBackend,
    policy: RuntimeModulePolicy,
    dependencies: Vec<ApprovedImageArtifact>,
) -> io::Result<PreparedGpuRuntimePolicy> {
    let backend = runtime_backend(gpu_backend)
        .ok_or_else(|| invalid("the CPU backend has no GPU runtime module policy"))?;
    crate::gpu_runtime_policy_generator::validate_active_gpu_policy(&policy)?;
    let authorization = prepare_runtime_authorization_transport(repository, &policy, backend)?;
    let session_identity = authorization.session_identity;
    let args_before_plugin = vec!["--gpu-module-report-v1".to_owned()];
    let args_after_plugin = vec![
        approved_sha256.to_ascii_lowercase(),
        "--runtime-module-authorization-v1".to_owned(),
        authorization.artifact.path.to_string_lossy().into_owned(),
    ];
    // The manifest rides as a sealed dependency next to the plug-in, exactly like
    // the params-inspect path, so the worker resolves it by basename. The caller's
    // approved dependency artifacts are sealed alongside it: the preflight loads
    // the plug-in natively, so its imports must resolve here just as they do for
    // the render dispatch (#301 review).
    let mut preflight_dependencies = dependencies;
    preflight_dependencies.push(authorization.artifact.clone());
    let isolated = dispatch_approved_image_with_dependencies(
        repository,
        WorkerKind::Smart,
        plugin_path,
        approved_sha256,
        preflight_dependencies,
        &args_before_plugin,
        &args_after_plugin,
        Some(Duration::from_millis(30_000)),
    )?;
    // The synchronous dispatch has returned, so the worker has consumed the
    // manifest; drop the transport to remove the temp file.
    drop(authorization);
    if isolated.classification.as_str() != "ok" {
        return Err(invalid(format!(
            "GPU module-audit preflight worker did not succeed (classification: {}, exit_code: {}, stderr: {})",
            isolated.classification.as_str(),
            isolated.exit_code,
            isolated.stderr.trim()
        )));
    }
    let stdout = isolated.stdout.trim();
    if stdout.is_empty() {
        return Err(invalid("GPU module-audit preflight produced no report"));
    }
    // The preflight prints a combined report: the DLL-load `module_audit` the
    // secure dispatch already validated (require_module_audit), plus the
    // classified `gpu_module_report` this producer authenticates. Extract the
    // latter and authenticate it on its own.
    let combined: Value = serde_json::from_slice(stdout.as_bytes()).map_err(|error| {
        invalid(format!(
            "GPU module-audit preflight report is not valid JSON: {error}"
        ))
    })?;
    let report = combined.get("gpu_module_report").ok_or_else(|| {
        invalid("GPU module-audit preflight output is missing the gpu_module_report")
    })?;
    // Defense in depth: a report with an empty `modules` array authenticates
    // vacuously (zero modules to validate), so reject it here regardless of the
    // worker's own guarantee. A valid preflight loaded at least one authorized
    // module (the manifest carries at least one for the backend).
    if !report
        .get("modules")
        .and_then(Value::as_array)
        .is_some_and(|modules| !modules.is_empty())
    {
        return Err(invalid(
            "GPU module-audit preflight reported no authorized modules",
        ));
    }
    let module_report_json = serde_json::to_vec(report).map_err(|error| {
        invalid(format!(
            "could not re-serialize the GPU module report: {error}"
        ))
    })?;
    let system32 = canonical_system32()?;
    // Fail-fast: the render path re-authenticates before dispatch, but validate
    // here too so a mismatched policy/report surfaces at prepare time.
    authenticate_gpu_worker_report(
        &module_report_json,
        &session_identity,
        backend,
        WorkerModuleValidation {
            policy: &policy,
            sealed: &[],
            trusted: &[],
            system32: &system32,
        },
    )?;
    Ok(PreparedGpuRuntimePolicy {
        policy,
        module_report_json,
        session_identity,
        system32,
    })
}

pub(crate) fn decode_sha256_hex(value: &str) -> io::Result<[u8; 32]> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(invalid(
            "plugin SHA-256 must be exactly 64 hexadecimal characters",
        ));
    }
    let mut decoded = [0_u8; 32];
    for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
        let text = std::str::from_utf8(pair).expect("ASCII hex was validated");
        decoded[index] = u8::from_str_radix(text, 16)
            .map_err(|_| invalid("plugin SHA-256 contains invalid hexadecimal"))?;
    }
    Ok(decoded)
}

fn decimal_component(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && (value == "0" || !value.starts_with('0'))
}

fn is_owned_image_transport_name(name: &str) -> bool {
    let simple = [
        ("input-", ".rgba"),
        ("output-", ".rgba"),
        ("audio-", ".f32"),
        ("report-", ".json"),
        ("parameter-animation-", ".json"),
        ("aux-manifest-", ".json"),
    ];
    if simple.iter().any(|(prefix, suffix)| {
        name.strip_prefix(prefix)
            .and_then(|body| body.strip_suffix(suffix))
            .is_some_and(decimal_component)
    }) {
        return true;
    }

    // `layer-session-<nonce>-<index>.rgba` is the resident session's per-layer
    // transport (#268). `layer-<nonce>-<index>.rgba` was the deleted one-shot's
    // (#365); the prefix stays claimable so a file leaked by a crash before that
    // deletion is still reclaimed rather than left behind forever. Both are
    // broker-owned and must be reachable by the stale sweep when a crash skips
    // their normal deletion.
    [
        ("layer-", ".rgba"),
        ("layer-session-", ".rgba"),
        ("aux-", ".f32le"),
    ]
    .iter()
    .any(|(prefix, suffix)| {
        name.strip_prefix(prefix)
            .and_then(|body| body.strip_suffix(suffix))
            .and_then(|body| body.split_once('-'))
            .is_some_and(|(nonce, index)| decimal_component(nonce) && decimal_component(index))
    })
}

fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        return metadata.file_attributes() & 0x400 != 0;
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

pub(super) fn cleanup_stale_image_transport_before(
    root: &Path,
    now: SystemTime,
    stale_age: Duration,
) -> io::Result<()> {
    let canonical_root = root.canonicalize()?;
    for entry in fs::read_dir(root)? {
        let Ok(entry) = entry else { continue };
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !is_owned_image_transport_name(&name) {
            continue;
        }
        let path = root.join(&name);
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.file_type().is_file() || is_reparse_point(&metadata) {
            continue;
        }
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        let Ok(age) = now.duration_since(modified) else {
            continue;
        };
        if age <= stale_age {
            continue;
        }

        // Delete only the canonical regular file observed directly under this owned root.
        let Ok(canonical_path) = path.canonicalize() else {
            continue;
        };
        if canonical_path.parent() != Some(canonical_root.as_path())
            || canonical_path.file_name() != Some(entry.file_name().as_os_str())
        {
            continue;
        }
        let Ok(current) = fs::symlink_metadata(&canonical_path) else {
            continue;
        };
        if !current.file_type().is_file()
            || is_reparse_point(&current)
            || current.modified().ok() != Some(modified)
            || current.len() != metadata.len()
        {
            continue;
        }
        let _ = fs::remove_file(canonical_path);
    }
    Ok(())
}

pub(super) fn cleanup_stale_image_transport(root: &Path, now: SystemTime) -> io::Result<()> {
    cleanup_stale_image_transport_before(root, now, STALE_IMAGE_TRANSPORT_AGE)
}

/// Decodes an input image while enforcing the transport bounds. Public so the
/// harness's resident-session adapter can decode its cached input through the
/// same fail-closed limits every render entry applies.
pub fn decode_bounded_image(path: &Path, role: &str) -> io::Result<image::DynamicImage> {
    decode_bounded_image_for_format(path, role, RenderPixelFormat::Argb8)
}

/// Native chains keep the same dimension/pixel limits, with a bounded decode
/// budget matching their selected depth. Legacy RGBA8 callers keep 64 MiB.
pub fn decode_bounded_image_for_format(
    path: &Path,
    role: &str,
    format: RenderPixelFormat,
) -> io::Result<image::DynamicImage> {
    let mut reader = image::ImageReader::open(path)
        .map_err(|error| invalid(format!("{role} image open failed: {error}")))?
        .with_guessed_format()
        .map_err(|error| invalid(format!("{role} image format failed: {error}")))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_PIXELS * format.bytes_per_pixel());
    reader.limits(limits);
    reader
        .decode()
        .map_err(|error| invalid(format!("{role} image decode failed: {error}")))
}
