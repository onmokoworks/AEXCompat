use super::super::effect_chain::chain_raw_extension;
use super::super::live_session::inspected_render_capability;
use super::super::preflight::{
    Selection, aggregate_missing_suites, diagnostic_details, diagnostic_summary,
    discover_adjacent_imports, load_diagnostic_history, persist_diagnostic,
};
use super::super::render_contract::{
    ParameterInspectionState, TaskKind, apply_dynamic_ui_report, compatibility_matrix,
    failure_diagnostics, native_failure_status, parameter_inspection_state,
    parameter_inspection_status, prepare_render_preview, receive_task_result, render_diagnostics,
    report_ui_output_failure, user_changed_diagnostic_status,
};
use super::super::viewer::PREVIEW_TEXTURE_OPTIONS;
use super::{HarnessApp, normalize_inspected_ui_parameters};
use crate::gui_state::reset_all;
use eframe::egui;
use std::fs;
use std::path::Path;
use std::time::Instant;

pub(in crate::windows) const LIVE_RENDER_DEBOUNCE: std::time::Duration =
    std::time::Duration::from_millis(16);

impl HarnessApp {
    pub(in crate::windows) fn queue_parameter_transition(
        &mut self,
        slot: u32,
        supervised: bool,
        now: Instant,
    ) {
        if supervised {
            self.pending_parameter_slot = Some(slot);
            self.live_render_due = Some(now + LIVE_RENDER_DEBOUNCE);
        } else if self.live_render {
            self.pending_live_render = true;
            self.live_render_due = Some(now + LIVE_RENDER_DEBOUNCE);
        }
    }

    pub(in crate::windows) fn reset_all_parameters(&mut self, now: Instant) -> bool {
        if !reset_all(&mut self.parameters, &self.parameter_defaults) {
            return false;
        }
        self.clear_render_output();
        self.pending_parameter_slot = None;
        self.pending_live_render = self.live_render;
        self.live_render_due = self.live_render.then(|| now + LIVE_RENDER_DEBOUNCE);
        true
    }

    pub(super) fn dispatch_pending_parameter_change(&mut self, ctx: &egui::Context) {
        if let Some(due) = self.live_render_due {
            if self.busy || Instant::now() < due {
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
                return;
            }
            self.live_render_due = None;
            if let Some(slot) = self.pending_parameter_slot.take() {
                self.pending_live_render = false;
                self.render_after_parameter_change = self.live_render && self.input_image.is_some();
                self.trigger_button(slot);
                return;
            } else if self.pending_live_render && self.live_render && self.input_image.is_some() {
                self.pending_live_render = false;
                self.quick_render();
                return;
            }
        }
        if !self.busy
            && let Some((slot, size)) = self.pending_custom_ui_draw.take()
        {
            self.dispatch_custom_ui_draw(slot, size);
        }
    }

    pub(in crate::windows) fn poll(&mut self, ctx: &egui::Context) {
        let result = self.receiver.as_ref().and_then(receive_task_result);
        let Some(mut result) = result else {
            if self.busy {
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
            }
            return;
        };
        if self.task_kind == TaskKind::RenderChain {
            result.operation = Some("render_image".into());
            if self
                .chain_render_fingerprint
                .take()
                .is_some_and(|expected| expected != self.current_render_input_fingerprint())
            {
                let cleanup_error = result.output.take().and_then(|path| {
                    // Only paths derived from this operation's owned output,
                    // never an arbitrary native report path.
                    let format = serde_json::from_str::<serde_json::Value>(&result.body)
                        .ok()
                        .and_then(|report| {
                            serde_json::from_value(report["pixel_format"].clone()).ok()
                        });
                    let raw_error = format.and_then(chain_raw_extension).and_then(|extension| {
                        fs::remove_file(path.with_extension(extension)).err()
                    });
                    fs::remove_file(path).err().or(raw_error)
                });
                result.success = false;
                result.body = report_ui_output_failure(
                    &result.body,
                    &format!(
                        "Render settings changed while the chain was running; render again.{}",
                        cleanup_error.map_or_else(String::new, |error| format!(
                            " Output cleanup failed: {error}"
                        )),
                    ),
                );
            }
        }
        let prepared_preview: Option<(Option<std::path::PathBuf>, egui::ColorImage)> =
            if result.success && result.operation.as_deref() == Some("render_image") {
                if let Some(image) = result.preview_image.take() {
                    Some((result.output.clone(), image))
                } else {
                    match prepare_render_preview(
                        result.success,
                        result.operation.as_deref(),
                        result.output.as_deref(),
                    ) {
                        Ok(preview) => preview.map(|(path, image)| (Some(path), image)),
                        Err(error) => {
                            result.success = false;
                            result.output = None;
                            result.body = report_ui_output_failure(&result.body, &error);
                            None
                        }
                    }
                }
            } else {
                None
            };
        let task_kind = self.task_kind;
        let was_rendering = self.rendering;
        self.busy = false;
        self.rendering = false;
        if result.diagnostic_eligible || (!result.success && result.identity.is_some()) {
            if let (Some(identity), Some(operation)) = (&result.identity, &result.operation) {
                let summary = diagnostic_summary(result.success, &result.body);
                let details = diagnostic_details(result.success, &result.body);
                match persist_diagnostic(
                    &self.repository,
                    identity,
                    operation,
                    result.success,
                    &summary,
                    &details,
                ) {
                    Ok(_) => {
                        self.diagnostic_warning = None;
                        self.diagnostic_history = self
                            .selection
                            .as_ref()
                            .map(|selection| {
                                load_diagnostic_history(&self.repository, &selection.sha256)
                            })
                            .unwrap_or_default();
                        self.missing_suite_aggregate = aggregate_missing_suites(&self.repository);
                    }
                    Err(error) => {
                        self.diagnostic_warning = Some(format!("Diagnostic save warning: {error}"))
                    }
                }
            }
        }
        self.failure_diagnostics = (!result.success)
            .then(|| failure_diagnostics(&result.body))
            .flatten();
        if !result.success {
            self.render_diagnostics = None;
        }
        self.matrix_results = serde_json::from_str(&result.body)
            .ok()
            .as_ref()
            .and_then(compatibility_matrix)
            .unwrap_or_default();
        self.status = if result.success {
            "Completed"
        } else {
            native_failure_status(result.operation.as_deref(), &result.body)
        }
        .into();
        let mut inspect_selected_aex = false;
        if task_kind == TaskKind::IdentifyAex && result.success {
            let mut lines = result.body.lines();
            if let (Some(path), Some(size), Some(hash)) = (lines.next(), lines.next(), lines.next())
            {
                // A newly selected AEX replaces whatever the resident worker
                // was opened for.
                self.close_live_session();
                self.selection = Some(Selection {
                    path: path.into(),
                    size: size.parse().unwrap_or(0),
                    sha256: hash.into(),
                    modified: fs::metadata(path)
                        .ok()
                        .and_then(|value| value.modified().ok()),
                });
                self.session_approved = true;
                self.approved_dependencies.clear();
                self.approval_check = false;
                self.selection_stale = false;
                self.diagnostic_history = load_diagnostic_history(&self.repository, hash);
                match discover_adjacent_imports(Path::new(path)) {
                    Ok(discovery) => {
                        self.accept_adjacent_discovery(discovery);
                        match self.approve_session() {
                            Ok(()) => inspect_selected_aex = true,
                            Err(error) => {
                                self.invalidate_session_approval(
                                    "Automatic dependency manifest validation failed.",
                                );
                                self.report = error;
                            }
                        }
                    }
                    Err(error) => {
                        self.invalidate_session_approval(
                            "Automatic adjacent dependency discovery failed safely.",
                        );
                        self.report = error;
                    }
                }
            }
        }
        let mut effect_controls_ready = false;
        let mut inspection_blocker = None;
        if task_kind == TaskKind::InspectParameters {
            // Inspection is the sole capability authority.  Clear every
            // path/source/override before accepting new facts so a failed,
            // missing, malformed, or contradictory result cannot inherit the
            // previously selected plug-in's route.
            self.close_live_session();
            self.smart_render = false;
            self.smart_render_advertised = None;
            self.smart_render_capability = None;
            self.smart_render_manual_override = false;
            if result.success {
                let accepted = (|| -> Result<_, String> {
                    let report = serde_json::from_str::<serde_json::Value>(&result.body)
                        .map_err(|error| format!("inspection report is invalid JSON: {error}"))?;
                    let capability = inspected_render_capability(&report)?;
                    let parameters = serde_json::from_value::<
                        Vec<aexcompat_broker::image_render::InteractiveParameter>,
                    >(report["parameters"].clone())
                    .map_err(|error| format!("inspection parameters are invalid: {error}"))?;
                    let audio_effect_only = report["worker_diagnostics"]["audio_effect_only"]
                        .as_bool()
                        .unwrap_or(false);
                    let inspection_state = parameter_inspection_state(&report, &parameters)?;
                    let collapsed_groups = crate::shared_ui::initially_collapsed_groups(
                        &parameters,
                        &report["worker_diagnostics"],
                    );
                    let initial_update_params_ui = report.get("initial_update_params_ui").cloned();
                    let initial_update_params_ui_error = report
                        .get("initial_update_params_ui_error")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned);
                    Ok((
                        capability,
                        parameters,
                        audio_effect_only,
                        inspection_state,
                        collapsed_groups,
                        initial_update_params_ui,
                        initial_update_params_ui_error,
                    ))
                })();
                match accepted {
                    Ok((
                        capability,
                        parameters,
                        audio_effect_only,
                        inspection_state,
                        collapsed_groups,
                        initial_update_params_ui,
                        initial_update_params_ui_error,
                    )) => {
                        self.parameters = normalize_inspected_ui_parameters(&parameters);
                        self.custom_ui_surfaces.clear();
                        self.pending_custom_ui_draw = self
                            .parameters
                            .iter()
                            .find(|parameter| {
                                parameter.kind == "arbitrary_data"
                                    && (parameter.custom_ui_events & 4) != 0
                            })
                            .map(|parameter| {
                                let [w, h] = parameter.control_size;
                                let size = if w >= 16 && h >= 16 {
                                    [w.min(2048), h.min(2048)]
                                } else {
                                    [203, 120]
                                };
                                (parameter.slot, size)
                            });
                        self.collapsed_groups = collapsed_groups;
                        let initial_update_status = initial_update_params_ui
                            .as_ref()
                            .and_then(|initial_report| {
                                apply_dynamic_ui_report(&mut self.parameters, initial_report);
                                user_changed_diagnostic_status(initial_report)
                            })
                            .or_else(|| {
                                initial_update_params_ui_error.map(|error| {
                                    format!(
                                        "PF_Cmd_UPDATE_PARAMS_UI failed during inspection; keeping PARAMS_SETUP UI state ({error})."
                                    )
                                })
                            });
                        self.parameter_defaults = self.parameters.clone();
                        self.parameter_inspection_state = inspection_state;
                        self.audio_effect_only = audio_effect_only;
                        self.smart_render = capability.smart_render_advertised;
                        self.smart_render_advertised = Some(capability.smart_render_advertised);
                        self.smart_render_capability = Some(capability);
                        effect_controls_ready = true;
                        self.status = if self.mac_dependency_notice().is_some() {
                            "Effect Controls loaded, but this AEX cannot render on macOS because it has dependency DLLs."
                                .into()
                        } else {
                            initial_update_status.unwrap_or_else(|| {
                                parameter_inspection_status(
                                    inspection_state,
                                    &self.parameters,
                                    self.smart_render,
                                )
                            })
                        };
                    }
                    Err(error) => {
                        self.parameters.clear();
                        self.parameter_defaults.clear();
                        self.collapsed_groups.clear();
                        self.custom_ui_surfaces.clear();
                        self.pending_custom_ui_draw = None;
                        self.parameter_inspection_state = ParameterInspectionState::Failed;
                        self.audio_effect_only = false;
                        self.status = "Effect Controls capability inspection failed safely; rendering is blocked.".into();
                        inspection_blocker = Some(error);
                    }
                }
            } else {
                self.parameters.clear();
                self.parameter_defaults.clear();
                self.collapsed_groups.clear();
                self.custom_ui_surfaces.clear();
                self.pending_custom_ui_draw = None;
                self.parameter_inspection_state = ParameterInspectionState::Failed;
                self.audio_effect_only = false;
            }
        }
        if let Some((output, image)) = prepared_preview {
            self.render_diagnostics = serde_json::from_str(&result.body)
                .ok()
                .as_ref()
                .and_then(render_diagnostics);
            self.output_image = output;
            if let Some(existing) = self.preview.as_mut()
                && existing.size() == image.size
            {
                existing.set(image, PREVIEW_TEXTURE_OPTIONS);
            } else {
                self.preview = Some(ctx.load_texture("output", image, PREVIEW_TEXTURE_OPTIONS));
            }
            self.viewer_mode = if self.viewer_mode == 2 && self.input_preview.is_some() {
                2
            } else {
                1
            };
            self.status = "AEX output ready.".into();
            self.refresh_pixel_comparison();
        } else if was_rendering || result.operation.as_deref() == Some("render_image") {
            self.output_image = None;
            self.preview = None;
            self.pixel_comparison = None;
            self.viewer_mode = 1;
        }
        if let TaskKind::CustomUiInteract(slot) = task_kind {
            if result.success {
                match serde_json::from_str::<aexcompat_broker::image_render::CustomUiDrawResult>(
                    &result.body,
                ) {
                    Ok(draw_result) => {
                        let target_slot = draw_result.slot;
                        self.custom_ui_surfaces.insert(
                            target_slot,
                            crate::shared_ui::CustomUiSurfaceState {
                                surface_size: draw_result.surface_size,
                                commands: draw_result.commands,
                                loading: false,
                                error: None,
                            },
                        );
                        if let Some(updated_summary) = draw_result.updated_arbitrary_summary
                            && let Some(parameter) = self
                                .parameters
                                .iter_mut()
                                .find(|value| value.slot == target_slot)
                        {
                            parameter.debug_summary = Some(updated_summary);
                        }
                        if draw_result.changed_value {
                            self.clear_render_output();
                            if self.live_render && self.input_image.is_some() {
                                self.pending_live_render = true;
                                self.live_render_due = Some(Instant::now() + LIVE_RENDER_DEBOUNCE);
                            }
                        }
                    }
                    Err(error) => {
                        let entry = self.custom_ui_surfaces.entry(slot).or_default();
                        entry.loading = false;
                        entry.error = Some(format!("Invalid Custom UI payload: {error}"));
                    }
                }
            } else {
                let entry = self.custom_ui_surfaces.entry(slot).or_default();
                entry.loading = false;
                entry.error = Some(
                    super::super::render_contract::visible_report_summary(&result.body)
                        .unwrap_or_else(|| "Custom UI draw failed".into()),
                );
            }
        }
        if result.success
            && let Ok(report) = serde_json::from_str::<serde_json::Value>(&result.body)
        {
            apply_dynamic_ui_report(&mut self.parameters, &report);
            if let Some(status) = user_changed_diagnostic_status(&report) {
                self.status = status;
            }
        }
        self.report = inspection_blocker.unwrap_or(result.body);
        self.receiver = None;
        self.task_kind = TaskKind::Generic;
        let was_render_after_param = self.render_after_parameter_change;
        self.render_after_parameter_change = false;
        if inspect_selected_aex {
            self.inspect_parameters_async();
        } else if effect_controls_ready && self.mac_dependency_notice().is_none() {
            self.start_live_render_if_ready();
        } else if was_render_after_param && result.success {
            self.pending_live_render = false;
            self.quick_render();
        } else if !was_render_after_param
            && result.operation.as_deref() == Some("render_image")
            && self.pending_live_render
            && self.live_render
            && self.pending_parameter_slot.is_none()
            && self.current_image_render_ready()
        {
            self.pending_live_render = false;
            self.live_render_due = None;
            self.quick_render();
        }
    }
}
