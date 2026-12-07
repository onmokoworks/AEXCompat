mod analysis_panel;
mod analysis_render_settings;
mod effect_controls;
mod eframe_impl;
mod inspection;
mod polling;
mod render_actions;
mod selection;
mod state;
mod viewer_panels;

#[cfg(test)]
pub(super) use polling::LIVE_RENDER_DEBOUNCE;
#[cfg(all(windows, test))]
pub(super) use render_actions::AegpRoundtripDispatch;
#[cfg(windows)]
pub(super) use render_actions::should_fallback_auto_opencl_error;
pub(super) use render_actions::show_aegp_roundtrip_actions;
#[cfg(windows)]
pub(super) use state::same_windows_path;
pub(super) use state::{
    HarnessApp, approved_dependency_search_dirs, canonical_runtime_dependency_root,
    normalize_inspected_ui_parameters, parameters_for_native_action,
};
