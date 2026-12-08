use super::super::effect_chain::EffectChainSlot;
use super::super::live_session::InspectedRenderCapability;
#[cfg(windows)]
use super::super::live_session::{LiveCommand, LiveSessionHandle};
use super::super::preflight::{
    DiagnosticHistory, DispatchIdentity, MissingSuiteAggregate, PreflightImportWarning, Selection,
    SessionDependency, TaskResult, aggregate_missing_suites,
};
use super::super::render_contract::{
    FailureDiagnostics, MatrixCase, ParameterInspectionState, PixelComparison, RenderDiagnostics,
    TaskKind, render_input_fingerprint,
};
use super::super::ui::AexUiKit;
use super::super::viewer::canonical_deverbatim;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::Instant;

pub(in crate::windows) fn normalize_inspected_ui_parameters(
    parameters: &[aexcompat_broker::image_render::InteractiveParameter],
) -> Vec<aexcompat_broker::image_render::InteractiveParameter> {
    parameters
        .iter()
        .cloned()
        .map(|mut parameter| {
            if matches!(
                parameter.kind.as_str(),
                "integer" | "float" | "path" | "popup"
            ) && parameter.value.is_finite()
                && parameter.minimum.is_finite()
                && parameter.maximum.is_finite()
                && parameter.minimum <= parameter.maximum
            {
                parameter.use_declared_default =
                    parameter.value < parameter.minimum || parameter.value > parameter.maximum;
            }
            parameter
        })
        .collect()
}

pub(in crate::windows) fn parameters_for_native_action(
    parameters: &[aexcompat_broker::image_render::InteractiveParameter],
    defaults: &[aexcompat_broker::image_render::InteractiveParameter],
) -> Vec<aexcompat_broker::image_render::InteractiveParameter> {
    parameters
        .iter()
        .filter(|parameter| {
            if matches!(
                parameter.kind.as_str(),
                "layer" | "group_start" | "group_end" | "button" | "custom" | "no_data"
            ) {
                return false;
            }
            if parameter.kind != "arbitrary_data" {
                return true;
            }
            let default_was_unsendable = defaults.iter().any(|default| {
                default.slot == parameter.slot
                    && default.kind == "arbitrary_data"
                    && default.debug_summary.is_none()
            });
            !(default_was_unsendable
                && parameter.debug_summary.as_deref().is_none_or(str::is_empty))
        })
        .cloned()
        .collect()
}

pub(in crate::windows) fn canonical_runtime_dependency_root(
    path: &Path,
) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err("Runtime dependency folder must be an absolute path.".into());
    }
    let canonical = canonical_deverbatim(path)
        .map_err(|error| format!("Runtime dependency folder is unavailable: {error}"))?;
    if !canonical.is_dir() {
        return Err("Runtime dependency folder is not a directory.".into());
    }
    let text = canonical
        .to_str()
        .ok_or("Runtime dependency folder must be UTF-8.")?;
    if text.contains(';') {
        return Err("Runtime dependency folder must not contain ';'.".into());
    }
    Ok(canonical)
}

pub(in crate::windows) fn same_windows_path(left: &Path, right: &Path) -> bool {
    left.as_os_str()
        .to_string_lossy()
        .eq_ignore_ascii_case(&right.as_os_str().to_string_lossy())
}

pub(in crate::windows) fn approved_dependency_search_dirs(
    plugin_path: &Path,
    dependencies: &[aexcompat_broker::secure_image_dispatch::ApprovedImageArtifact],
    runtime_roots: &[PathBuf],
) -> Result<Vec<PathBuf>, String> {
    let plugin_parent = plugin_path
        .parent()
        .ok_or("Selected AEX has no parent folder.")?;
    let mut roots = vec![plugin_parent.to_path_buf()];
    for dependency in dependencies {
        let parent = dependency
            .path
            .parent()
            .ok_or("Approved dependency has no parent folder.")?;
        if !roots.iter().any(|root| same_windows_path(root, parent)) {
            roots.push(parent.to_path_buf());
        }
    }
    for root in runtime_roots {
        if !roots.iter().any(|seen| same_windows_path(seen, root)) {
            roots.push(root.clone());
        }
    }
    if roots.len() > 16 {
        return Err("At most 16 dependency search folders may be approved.".into());
    }
    Ok(roots)
}

pub(in crate::windows) struct HarnessApp {
    pub(in crate::windows) ui_kit: AexUiKit,
    pub(in crate::windows) licenses: crate::licenses::LicenseWindow,
    pub(in crate::windows) repository: PathBuf,
    pub(in crate::windows) selection: Option<Selection>,
    pub(in crate::windows) effect_chain: Vec<EffectChainSlot>,
    pub(in crate::windows) active_effect: usize,
    pub(in crate::windows) chain_render_fingerprint: Option<String>,
    pub(in crate::windows) session_approved: bool,
    pub(in crate::windows) dependencies: Vec<SessionDependency>,
    pub(in crate::windows) approved_dependencies:
        Vec<aexcompat_broker::secure_image_dispatch::ApprovedImageArtifact>,
    pub(in crate::windows) runtime_dependency_roots: Vec<PathBuf>,
    pub(in crate::windows) approval_check: bool,
    pub(in crate::windows) trust_rebuilds: bool,
    pub(in crate::windows) selection_stale: bool,
    pub(in crate::windows) last_identity_check: Instant,
    pub(in crate::windows) input_image: Option<PathBuf>,
    pub(in crate::windows) audio_input: Option<PathBuf>,
    pub(in crate::windows) audio_effect_only: bool,
    pub(in crate::windows) input_preview: Option<egui::TextureHandle>,
    pub(in crate::windows) output_image: Option<PathBuf>,
    pub(in crate::windows) preview: Option<egui::TextureHandle>,
    pub(in crate::windows) reference_image: Option<PathBuf>,
    pub(in crate::windows) reference_preview: Option<egui::TextureHandle>,
    pub(in crate::windows) viewer_open: bool,
    pub(in crate::windows) viewer_mode: u8,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(in crate::windows) preview_resolution: u8,
    pub(in crate::windows) viewer_zoom: f32,
    pub(in crate::windows) viewer_pan: egui::Vec2,
    pub(in crate::windows) show_analysis_panel: bool,
    pub(in crate::windows) analysis_panel_width: f32,
    pub(in crate::windows) pixel_comparison: Option<Result<PixelComparison, String>>,
    pub(in crate::windows) parameters: Vec<aexcompat_broker::image_render::InteractiveParameter>,
    pub(in crate::windows) parameter_defaults:
        Vec<aexcompat_broker::image_render::InteractiveParameter>,
    /// Group (topic) slots twirled closed in Effect Controls.
    pub(in crate::windows) collapsed_groups: std::collections::BTreeSet<u32>,
    pub(in crate::windows) custom_ui_surfaces:
        std::collections::BTreeMap<u32, crate::shared_ui::CustomUiSurfaceState>,
    pub(in crate::windows) pending_custom_ui_draw: Option<(u32, [u16; 2])>,
    pub(in crate::windows) parameter_inspection_state: ParameterInspectionState,
    pub(in crate::windows) host_context: Option<aexcompat_broker::render_request::HostContext>,
    pub(in crate::windows) smart_render: bool,
    pub(in crate::windows) smart_render_advertised: Option<bool>,
    pub(in crate::windows) smart_render_capability: Option<InspectedRenderCapability>,
    pub(in crate::windows) smart_render_manual_override: bool,
    pub(in crate::windows) pixel_format: aexcompat_broker::image_render::RenderPixelFormat,
    pub(in crate::windows) negotiate_output: bool,
    pub(in crate::windows) gpu_backend: aexcompat_broker::image_render::RenderGpuBackend,
    pub(in crate::windows) frame: i32,
    pub(in crate::windows) frames_per_second: u32,
    pub(in crate::windows) frame_time_step: i32,
    pub(in crate::windows) duration_frames: i32,
    pub(in crate::windows) custom_ui_click_point: [u16; 2],
    pub(in crate::windows) custom_ui_click_color: [f32; 4],
    pub(in crate::windows) apply_custom_ui_click_to_render: bool,
    pub(in crate::windows) apply_custom_ui_draw_to_render: bool,
    pub(in crate::windows) custom_ui_drag_end: [u16; 2],
    pub(in crate::windows) custom_ui_drag_steps: u8,
    pub(in crate::windows) custom_ui_keycode: u32,
    pub(in crate::windows) custom_ui_key_modifiers: u16,
    pub(in crate::windows) busy: bool,
    pub(in crate::windows) rendering: bool,
    pub(in crate::windows) status: String,
    pub(in crate::windows) report: String,
    pub(in crate::windows) render_diagnostics: Option<RenderDiagnostics>,
    pub(in crate::windows) failure_diagnostics: Option<FailureDiagnostics>,
    pub(in crate::windows) matrix_results: Vec<MatrixCase>,
    pub(in crate::windows) receiver: Option<Receiver<TaskResult>>,
    pub(in crate::windows) task_kind: TaskKind,
    pub(in crate::windows) inspect_after_refresh: bool,
    pub(in crate::windows) diagnostic_history: DiagnosticHistory,
    pub(in crate::windows) missing_suite_aggregate: MissingSuiteAggregate,
    pub(in crate::windows) preflight_warnings: Vec<PreflightImportWarning>,
    pub(in crate::windows) diagnostic_warning: Option<String>,
    pub(in crate::windows) live_render: bool,
    pub(in crate::windows) pending_parameter_slot: Option<u32>,
    pub(in crate::windows) pending_live_render: bool,
    pub(in crate::windows) live_render_due: Option<Instant>,
    pub(in crate::windows) render_after_parameter_change: bool,
    /// Command channel into the background session thread (issue #107); the
    /// resident worker lives on the other side of it. Dropped with the app,
    /// which closes the session gracefully. The session transport is
    /// Windows-only; other targets keep the one-shot path.
    #[cfg(windows)]
    pub(in crate::windows) live_session: Option<LiveSessionHandle>,
}

impl HarnessApp {
    pub(in crate::windows) fn new(repository: PathBuf) -> Self {
        let missing_suite_aggregate = aggregate_missing_suites(&repository);
        Self {
            ui_kit: AexUiKit::default(),
            licenses: crate::licenses::LicenseWindow::default(),
            repository,
            selection: None,
            effect_chain: Vec::new(),
            active_effect: 0,
            chain_render_fingerprint: None,
            session_approved: false,
            dependencies: Vec::new(),
            approved_dependencies: Vec::new(),
            runtime_dependency_roots: Vec::new(),
            approval_check: false,
            trust_rebuilds: false,
            selection_stale: false,
            last_identity_check: Instant::now(),
            input_image: None,
            audio_input: None,
            audio_effect_only: false,
            input_preview: None,
            output_image: None,
            preview: None,
            reference_image: None,
            reference_preview: None,
            viewer_open: false,
            viewer_mode: 0,
            preview_resolution: 0,
            viewer_zoom: 1.0,
            viewer_pan: egui::Vec2::ZERO,
            show_analysis_panel: true,
            analysis_panel_width: 380.0,
            pixel_comparison: None,
            parameters: Vec::new(),
            parameter_defaults: Vec::new(),
            collapsed_groups: std::collections::BTreeSet::new(),
            custom_ui_surfaces: std::collections::BTreeMap::new(),
            pending_custom_ui_draw: None,
            parameter_inspection_state: ParameterInspectionState::NotSelected,
            host_context: None,
            smart_render: false,
            smart_render_advertised: None,
            smart_render_capability: None,
            smart_render_manual_override: false,
            pixel_format: aexcompat_broker::image_render::RenderPixelFormat::Argb8,
            negotiate_output: false,
            gpu_backend: aexcompat_broker::image_render::RenderGpuBackend::Auto,
            frame: 0,
            frames_per_second: 30,
            frame_time_step: 1,
            duration_frames: 300,
            custom_ui_click_point: [20, 20],
            custom_ui_click_color: [0.125, 0.25, 0.75, 1.0],
            apply_custom_ui_click_to_render: false,
            apply_custom_ui_draw_to_render: false,
            custom_ui_drag_end: [20, 20],
            custom_ui_drag_steps: 4,
            custom_ui_keycode: 0x8000_0041,
            custom_ui_key_modifiers: 0,
            busy: false,
            rendering: false,
            status: "Select an AEX file. Effect Controls inspection runs in an isolated worker."
                .into(),
            report: String::new(),
            render_diagnostics: None,
            failure_diagnostics: None,
            matrix_results: Vec::new(),
            receiver: None,
            task_kind: TaskKind::Generic,
            inspect_after_refresh: false,
            diagnostic_history: DiagnosticHistory::default(),
            missing_suite_aggregate,
            preflight_warnings: Vec::new(),
            diagnostic_warning: None,
            live_render: true,
            pending_parameter_slot: None,
            pending_live_render: false,
            live_render_due: None,
            render_after_parameter_change: false,
            #[cfg(windows)]
            live_session: None,
        }
    }

    pub(in crate::windows) fn clear_render_output(&mut self) {
        self.output_image = None;
        self.preview = None;
        self.pixel_comparison = None;
    }

    pub(in crate::windows) fn invalidate_render_output(&mut self) {
        self.clear_render_output();
        self.viewer_mode = 0;
    }

    pub(in crate::windows) fn reset_session_and_ui_state(&mut self) {
        self.close_live_session();
        self.smart_render = self.smart_render_advertised.unwrap_or(false);
        self.smart_render_manual_override = false;
        self.pixel_format = aexcompat_broker::image_render::RenderPixelFormat::Argb8;
        self.gpu_backend = aexcompat_broker::image_render::RenderGpuBackend::Auto;
        self.preview_resolution = 0;
        self.negotiate_output = false;
        self.frame = 0;
        self.host_context = None;
        self.apply_custom_ui_click_to_render = false;
        self.apply_custom_ui_draw_to_render = false;
        self.viewer_zoom = 1.0;
        self.viewer_pan = egui::Vec2::ZERO;
        self.failure_diagnostics = None;
        self.render_diagnostics = None;
        self.matrix_results.clear();
        self.report.clear();
        self.custom_ui_surfaces.clear();
        self.pending_custom_ui_draw = None;
        self.pending_parameter_slot = None;
        self.render_after_parameter_change = false;
        self.pending_live_render = false;
        self.live_render_due = None;
        crate::gui_state::reset_all(&mut self.parameters, &self.parameter_defaults);
        for stage in &mut self.effect_chain {
            stage.editor.smart_render = stage.editor.smart_render_advertised.unwrap_or(false);
            stage.editor.smart_render_manual_override = false;
            stage.editor.host_context = None;
            stage.editor.apply_custom_ui_click_to_render = false;
            stage.editor.apply_custom_ui_draw_to_render = false;
            crate::gui_state::reset_all(
                &mut stage.editor.parameters,
                &stage.editor.parameter_defaults,
            );
        }
        self.save_active_effect();
        self.clear_render_output();
        self.status = "Session and render settings reset.".into();
        if self.selection.is_some() && !self.busy {
            if self.session_approved
                && !self.selection_stale
                && (self.smart_render_capability.is_none()
                    || self.parameter_inspection_state == ParameterInspectionState::Failed)
            {
                self.inspect_parameters_async();
            } else if self.live_render && self.current_image_render_ready() {
                self.pending_live_render = true;
                self.live_render_due = Some(Instant::now());
            }
        }
    }

    pub(in crate::windows) fn close_selected_aex(&mut self) {
        self.close_live_session();
        self.custom_ui_surfaces.clear();
        self.pending_custom_ui_draw = None;
        self.selection = None;
        self.session_approved = false;
        self.dependencies.clear();
        self.approved_dependencies.clear();
        self.runtime_dependency_roots.clear();
        self.approval_check = false;
        self.trust_rebuilds = false;
        self.selection_stale = false;
        self.diagnostic_history = DiagnosticHistory::default();
        self.diagnostic_warning = None;
        self.preflight_warnings.clear();
        self.parameters.clear();
        self.parameter_defaults.clear();
        self.collapsed_groups.clear();
        self.parameter_inspection_state = ParameterInspectionState::NotSelected;
        self.audio_input = None;
        self.audio_effect_only = false;
        self.smart_render = false;
        self.smart_render_advertised = None;
        self.smart_render_capability = None;
        self.smart_render_manual_override = false;
        self.host_context = None;
        self.inspect_after_refresh = false;
        self.pending_parameter_slot = None;
        self.pending_live_render = false;
        self.live_render_due = None;
        self.render_after_parameter_change = false;
        self.render_diagnostics = None;
        self.failure_diagnostics = None;
        self.matrix_results.clear();
        self.invalidate_render_output();
        self.status =
            "Select an AEX file. Effect Controls inspection runs in an isolated worker.".into();
        self.report.clear();
    }

    pub(in crate::windows) fn current_render_input_fingerprint(&self) -> String {
        render_input_fingerprint(
            &self.parameters,
            self.smart_render,
            self.pixel_format,
            self.gpu_backend,
            self.frame,
            self.duration_frames,
            self.frames_per_second,
            self.frame_time_step,
            self.host_context.as_ref(),
            self.audio_input.as_deref(),
            self.apply_custom_ui_click_to_render,
            self.apply_custom_ui_draw_to_render,
            self.custom_ui_click_point,
            self.custom_ui_click_color,
            self.negotiate_output,
        )
    }

    /// Returns an early warning when the selected AEX has dependency DLLs that
    /// the macOS x64 guest cannot load.
    pub(in crate::windows) fn mac_dependency_notice(
        &self,
    ) -> Option<crate::mac_gui_support::MacDependencyNotice> {
        if !crate::worker_backend::IS_MACOS_GUEST_BACKEND {
            return None;
        }
        crate::mac_gui_support::mac_dependency_notice(
            self.dependencies
                .iter()
                .map(|dependency| (dependency.path.as_path(), dependency.origin)),
        )
    }

    /// Tells the session thread to close the resident worker. Required
    /// whenever the AEX selection or its approval changes: the worker must
    /// not outlive the selection it was opened for.
    pub(in crate::windows) fn close_live_session(&mut self) {
        #[cfg(windows)]
        if let Some(handle) = &self.live_session {
            if handle.sender.send(LiveCommand::Close).is_err() {
                self.live_session = None;
            }
        }
        // The macOS guest keeps its resident session inside the backend.
        #[cfg(target_os = "macos")]
        crate::worker_backend::close_resident_session();
    }

    pub(in crate::windows) fn spawn<F>(&mut self, work: F)
    where
        F: FnOnce() -> Result<(String, Option<PathBuf>), String> + Send + 'static,
    {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let result = work();
            let _ = sender.send(match result {
                Ok((body, output)) => TaskResult {
                    success: true,
                    body,
                    output,
                    preview_image: None,
                    identity: None,
                    operation: None,
                    diagnostic_eligible: false,
                },
                Err(body) => TaskResult {
                    success: false,
                    body,
                    output: None,
                    preview_image: None,
                    identity: None,
                    operation: None,
                    diagnostic_eligible: false,
                },
            });
        });
        self.receiver = Some(receiver);
        self.busy = true;
        self.task_kind = TaskKind::Generic;
    }

    pub(in crate::windows) fn spawn_native<F>(&mut self, operation: &'static str, work: F)
    where
        F: FnOnce() -> Result<(String, Option<PathBuf>), String> + Send + 'static,
    {
        let Some(selection) = self.selection.as_ref() else {
            return;
        };
        let identity = DispatchIdentity {
            sha256: selection.sha256.clone(),
            size: selection.size,
        };
        let diagnostic_eligible = true;
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let result = work();
            let (success, body, output) = match result {
                Ok((body, output)) => (true, body, output),
                Err(body) => (false, body, None),
            };
            let _ = sender.send(TaskResult {
                success,
                body,
                output,
                preview_image: None,
                identity: Some(identity),
                operation: Some(operation.into()),
                diagnostic_eligible,
            });
        });
        self.receiver = Some(receiver);
        self.busy = true;
        self.task_kind = TaskKind::Generic;
    }
}

#[cfg(test)]
mod reset_state_tests {
    use super::HarnessApp;
    use aexcompat_broker::image_render::{
        InteractiveParameter, RenderGpuBackend, RenderPixelFormat,
    };
    use eframe::egui;
    use std::path::PathBuf;

    #[test]
    fn reset_session_and_ui_state_recovers_from_manual_override_and_errors() {
        let mut app = HarnessApp::new(PathBuf::from("."));
        app.smart_render_advertised = Some(true);
        app.smart_render = false;
        app.smart_render_manual_override = true;
        app.pixel_format = RenderPixelFormat::Argb32f;
        app.gpu_backend = RenderGpuBackend::OpenCl;
        app.preview_resolution = 2;
        app.negotiate_output = true;
        app.frame = 42;
        app.viewer_zoom = 3.0;
        app.viewer_pan = egui::vec2(12.0, -8.0);
        app.report = "previous error".into();
        let default_param = InteractiveParameter {
            slot: 1,
            name: "Intensity".into(),
            kind: "float".into(),
            minimum: 0.0,
            maximum: 100.0,
            value: 25.0,
            use_declared_default: false,
            choices: Vec::new(),
            color: [255, 0, 0, 0],
            color_float: None,
            components: [0.0; 3],
            component_count: 0,
            layer_path: None,
            enabled: true,
            visible: true,
            supervised: false,
            debug_summary: None,
            custom_ui_events: 0,
            control_size: [0, 0],
        };
        let mut edited = default_param.clone();
        edited.value = 88.0;
        app.parameter_defaults = vec![default_param.clone()];
        app.parameters = vec![edited.clone()];

        // Unapproved selection must not bypass approval gate into inspect_parameters_async.
        app.selection = Some(super::Selection {
            path: PathBuf::from("test.aex"),
            size: 16,
            sha256: "0".repeat(64),
            modified: None,
        });
        app.session_approved = false;
        app.selection_stale = true;

        app.reset_session_and_ui_state();

        assert!(
            !app.busy,
            "unapproved/stale selection must not spawn worker"
        );
        assert!(app.smart_render);
        assert!(!app.smart_render_manual_override);
        assert_eq!(app.pixel_format, RenderPixelFormat::Argb8);
        assert_eq!(app.gpu_backend, RenderGpuBackend::Auto);
        assert_eq!(app.preview_resolution, 0);
        assert!(!app.negotiate_output);
        assert_eq!(app.frame, 0);
        assert_eq!(app.viewer_zoom, 1.0);
        assert_eq!(app.viewer_pan, egui::Vec2::ZERO);
        assert!(app.report.is_empty());
        assert_eq!(app.parameters[0].value, 25.0);
    }
}
