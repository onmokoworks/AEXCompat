// GUI とワーカーの間の窓口。画面はこのモジュールの関数だけを呼び、OS ごとの
// ワーカー（Windows はネイティブ worker、macOS は x64 guest）はここで切り替える。

#[cfg(windows)]
pub(crate) const IS_MACOS_GUEST_BACKEND: bool = false;
#[cfg(target_os = "macos")]
pub(crate) const IS_MACOS_GUEST_BACKEND: bool = true;

#[cfg(windows)]
pub(crate) const SUPPORTS_NEGOTIATE_OUTPUT: bool = false;
#[cfg(target_os = "macos")]
pub(crate) const SUPPORTS_NEGOTIATE_OUTPUT: bool = true;

#[cfg(windows)]
pub(crate) use aexcompat_broker::image_render::{
    inspect_experimental_via_discovery_in_place, render_experimental_image_with_auto_opencl_policy,
    trigger_experimental_button, update_experimental_params_ui,
};

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_experimental_image_with_approved_dependencies_and_search_dirs(
    repository: &std::path::Path,
    plugin_path: &std::path::Path,
    approved_sha256: &str,
    input_path: &std::path::Path,
    output_path: &std::path::Path,
    parameters: &[aexcompat_broker::render_fixture::InteractiveParameter],
    timing: aexcompat_broker::image_render::RenderTiming,
    smart: bool,
    pixel_format: aexcompat_broker::image_render::RenderPixelFormat,
    host_context: Option<&aexcompat_broker::render_request::HostContext>,
    custom_ui_action: Option<aexcompat_broker::image_render::RenderUiAction>,
    gpu_backend: aexcompat_broker::image_render::RenderGpuBackend,
    dependencies: Vec<aexcompat_broker::secure_image_dispatch::ApprovedImageArtifact>,
    dependency_search_dirs: Vec<std::path::PathBuf>,
    _negotiate_output: bool,
) -> std::io::Result<serde_json::Value> {
    aexcompat_broker::image_render::render_experimental_image_with_approved_dependencies_and_search_dirs(
        repository,
        plugin_path,
        approved_sha256,
        input_path,
        output_path,
        parameters,
        timing,
        smart,
        pixel_format,
        host_context,
        custom_ui_action,
        gpu_backend,
        dependencies,
        dependency_search_dirs,
    )
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_native_image_with_dependencies(
    repository: &std::path::Path,
    plugin_path: &std::path::Path,
    inspected_sha256: &str,
    input: &aexcompat_broker::image_render::NativeImageInput,
    output_path: &std::path::Path,
    parameters: &[aexcompat_broker::render_fixture::InteractiveParameter],
    timing: aexcompat_broker::image_render::RenderTiming,
    smart: bool,
    host_context: Option<&aexcompat_broker::render_request::HostContext>,
    custom_ui_action: Option<aexcompat_broker::image_render::RenderUiAction>,
    gpu_backend: aexcompat_broker::image_render::RenderGpuBackend,
    dependencies: Vec<aexcompat_broker::secure_image_dispatch::ApprovedImageArtifact>,
    search_dirs: Vec<std::path::PathBuf>,
    _negotiate_output: bool,
) -> std::io::Result<serde_json::Value> {
    aexcompat_broker::image_render::render_native_image_with_dependencies(
        repository,
        plugin_path,
        inspected_sha256,
        input,
        output_path,
        parameters,
        timing,
        smart,
        host_context,
        custom_ui_action,
        gpu_backend,
        dependencies,
        search_dirs,
    )
}

#[cfg(target_os = "macos")]
pub(crate) use crate::macos::backend::{
    close_resident_session, inspect_experimental_via_discovery_in_place,
    render_experimental_image_with_approved_dependencies_and_search_dirs,
    render_experimental_image_with_auto_opencl_policy, render_native_image_with_dependencies,
    trigger_experimental_button, update_experimental_params_ui,
};

/// The worker executable a native render needs on Windows.
#[cfg(windows)]
pub(crate) fn required_render_worker_path(
    repository: &std::path::Path,
    _smart: bool,
) -> std::path::PathBuf {
    repository.join("target/minihost-build/aex_worker.exe")
}

/// Describes the missing worker when a render cannot start, or `None` when the
/// worker this OS renders with is in place.
#[cfg(windows)]
pub(crate) fn missing_render_worker(repository: &std::path::Path, smart: bool) -> Option<String> {
    let worker = required_render_worker_path(repository, smart);
    (!worker.is_file()).then(|| worker.display().to_string())
}

#[cfg(target_os = "macos")]
pub(crate) use crate::macos::backend::missing_render_worker;
