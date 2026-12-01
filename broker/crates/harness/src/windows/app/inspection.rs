use super::super::preflight::decode_sha256;
use super::super::render_contract::{ParameterInspectionState, TaskKind};
use super::{HarnessApp, approved_dependency_search_dirs, parameters_for_native_action};

impl HarnessApp {
    pub(super) fn inspect_parameters_async(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        let plugin_size = selection.size;
        let dependency_search_dirs = match approved_dependency_search_dirs(
            &plugin_path,
            &self.approved_dependencies,
            &self.runtime_dependency_roots,
        ) {
            Ok(roots) => roots,
            Err(error) => {
                self.invalidate_effect_controls_for_dependency_change();
                self.status = "Effect Controls inspection has invalid dependency folders.".into();
                self.report = error;
                return;
            }
        };
        self.status = "Loading Effect Controls...".into();
        self.parameter_inspection_state = ParameterInspectionState::Loading;
        self.spawn_native("inspect_parameters", move || {
            let expected_sha256 = decode_sha256(&hash)?;
            let (parameters, diagnostics) =
                crate::worker_backend::inspect_experimental_via_discovery_in_place(
                    &repository,
                    aexcompat_broker::secure_image_dispatch::ApprovedImageArtifact {
                        path: plugin_path.clone(),
                        expected_sha256,
                        expected_size: plugin_size,
                    },
                    dependency_search_dirs,
                )
                .map_err(|error| error.to_string())?;
            let mut report = serde_json::json!({
                "stage": "parameter_inspection",
                "parameters": parameters,
                "worker_diagnostics": diagnostics,
            });
            if diagnostics.get("update_params_ui_advertised") == Some(&serde_json::json!(true))
                && !parameters.is_empty()
            {
                // Pass no overrides for the initial post-inspection call so the
                // worker uses the exact PARAMS_SETUP defaults (including binary
                // arbitrary_data or out-of-range defaults that have not been
                // normalized for interactive payload encoding).
                match crate::worker_backend::update_experimental_params_ui(
                    &repository,
                    &plugin_path,
                    &hash,
                    &[],
                ) {
                    Ok(initial_update) => {
                        report["initial_update_params_ui"] = initial_update;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Unsupported => {}
                    Err(error) => {
                        report["initial_update_params_ui_error"] =
                            serde_json::json!(error.to_string());
                    }
                }
            }
            Ok((
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?,
                None,
            ))
        });
        self.task_kind = TaskKind::InspectParameters;
    }

    pub(super) fn inspect_external_dependencies(&mut self, missing_only: bool) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = if missing_only {
            "Inspecting missing external dependencies..."
        } else {
            "Inspecting all external dependencies..."
        }
        .into();
        self.spawn_native(
            if missing_only {
                "inspect_missing_dependencies"
            } else {
                "inspect_dependencies"
            },
            move || {
                let report =
                    aexcompat_broker::image_render::inspect_experimental_external_dependencies(
                        &repository,
                        &plugin_path,
                        &hash,
                        missing_only,
                    )
                    .map_err(|error| error.to_string())?;
                Ok((
                    serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?,
                    None,
                ))
            },
        );
    }

    pub(super) fn probe_options_dialog(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = "Probing the advertised options dialog...".into();
        self.spawn_native("probe_options_dialog", move || {
            let report = aexcompat_broker::image_render::probe_experimental_options_dialog(
                &repository,
                &plugin_path,
                &hash,
            )
            .map_err(|error| error.to_string())?;
            Ok((
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?,
                None,
            ))
        });
    }

    pub(super) fn probe_automatic_options_dialog(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = "Probing the sequence-requested options dialog...".into();
        self.spawn_native("probe_automatic_options_dialog", move || {
            let report =
                aexcompat_broker::image_render::probe_experimental_automatic_options_dialog(
                    &repository,
                    &plugin_path,
                    &hash,
                )
                .map_err(|error| error.to_string())?;
            Ok((
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?,
                None,
            ))
        });
    }

    pub(super) fn probe_nop_render(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = "Probing NOP_RENDER source passthrough...".into();
        self.spawn_native("probe_nop_render", move || {
            let report = aexcompat_broker::image_render::probe_experimental_nop_render(
                &repository,
                &plugin_path,
                &hash,
            )
            .map_err(|error| error.to_string())?;
            Ok((
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?,
                None,
            ))
        });
    }

    pub(super) fn probe_smart_nop_render(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = "Probing SmartFX NOP_RENDER source passthrough...".into();
        self.spawn_native("probe_smart_nop_render", move || {
            let report = aexcompat_broker::image_render::probe_experimental_smart_nop_render(
                &repository,
                &plugin_path,
                &hash,
            )
            .map_err(|error| error.to_string())?;
            Ok((
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?,
                None,
            ))
        });
    }

    pub(super) fn probe_input_buffer_write(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = "Probing advertised input-buffer write access...".into();
        self.spawn_native("probe_input_buffer_write", move || {
            let report = aexcompat_broker::image_render::probe_experimental_input_buffer_write(
                &repository,
                &plugin_path,
                &hash,
            )
            .map_err(|error| error.to_string())?;
            Ok((
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?,
                None,
            ))
        });
    }

    pub(super) fn probe_smart_input_buffer_write(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = "Probing SmartFX input-buffer write access...".into();
        self.spawn_native("probe_smart_input_buffer_write", move || {
            let report =
                aexcompat_broker::image_render::probe_experimental_smart_input_buffer_write(
                    &repository,
                    &plugin_path,
                    &hash,
                )
                .map_err(|error| error.to_string())?;
            Ok((
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?,
                None,
            ))
        });
    }

    pub(super) fn probe_frame_resize(&mut self, expand: bool) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = if expand {
            "Probing advertised FRAME_SETUP expansion...".into()
        } else {
            "Probing advertised FRAME_SETUP shrink...".into()
        };
        self.spawn_native(
            if expand {
                "probe_frame_expansion"
            } else {
                "probe_frame_shrink"
            },
            move || {
                let report = if expand {
                    aexcompat_broker::image_render::probe_experimental_expand_buffer(
                        &repository,
                        &plugin_path,
                        &hash,
                    )
                } else {
                    aexcompat_broker::image_render::probe_experimental_shrink_buffer(
                        &repository,
                        &plugin_path,
                        &hash,
                    )
                }
                .map_err(|error| error.to_string())?;
                Ok((
                    serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?,
                    None,
                ))
            },
        );
    }

    pub(super) fn probe_persistent_sequence(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = "Probing two frames in one isolated sequence...".into();
        self.spawn_native("probe_persistent_sequence", move || {
            let report = aexcompat_broker::image_render::probe_experimental_persistent_sequence(
                &repository,
                &plugin_path,
                &hash,
            )
            .map_err(|error| error.to_string())?;
            Ok((
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?,
                None,
            ))
        });
    }

    pub(super) fn probe_flattened_sequence(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = "Probing sequence save/reload ownership...".into();
        self.spawn_native("probe_flattened_sequence", move || {
            let report = aexcompat_broker::image_render::probe_experimental_flattened_sequence(
                &repository,
                &plugin_path,
                &hash,
            )
            .map_err(|error| error.to_string())?;
            Ok((
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?,
                None,
            ))
        });
    }

    pub(super) fn probe_copied_flattened_sequence(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = "Probing non-destructive sequence save...".into();
        self.spawn_native("probe_copied_flattened_sequence", move || {
            let report =
                aexcompat_broker::image_render::probe_experimental_copied_flattened_sequence(
                    &repository,
                    &plugin_path,
                    &hash,
                )
                .map_err(|error| error.to_string())?;
            Ok((
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?,
                None,
            ))
        });
    }

    pub(super) fn probe_custom_ui_cursor(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        self.status = "Dispatching an isolated custom UI cursor event...".into();
        let parameters = parameters_for_native_action(&self.parameters, &self.parameter_defaults);
        match aexcompat_broker::image_render::probe_experimental_custom_ui_cursor(
            &self.repository,
            &selection.path,
            &selection.sha256,
            &parameters,
        ) {
            Ok(report) => {
                self.status = "Custom UI requested the eyedropper cursor.".into();
                self.report = serde_json::to_string_pretty(&report).unwrap_or_default();
            }
            Err(error) => {
                self.status = "Custom UI cursor event failed safely.".into();
                self.report = error.to_string();
            }
        }
    }

    pub(super) fn probe_custom_ui_draw(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        self.status = "Recording an isolated custom UI draw event...".into();
        let parameters = parameters_for_native_action(&self.parameters, &self.parameter_defaults);
        match aexcompat_broker::image_render::probe_experimental_custom_ui_draw(
            &self.repository,
            &selection.path,
            &selection.sha256,
            &parameters,
        ) {
            Ok(report) => {
                self.status = "Custom UI draw commands were recorded safely.".into();
                self.report = serde_json::to_string_pretty(&report).unwrap_or_default();
                self.apply_custom_ui_draw_to_render = true;
                self.apply_custom_ui_click_to_render = false;
            }
            Err(error) => {
                self.status = "Custom UI draw event failed safely.".into();
                self.report = error.to_string();
            }
        }
    }

    pub(super) fn probe_custom_ui_lifecycle(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        self.status = "Dispatching an isolated custom UI lifecycle...".into();
        let parameters = parameters_for_native_action(&self.parameters, &self.parameter_defaults);
        match aexcompat_broker::image_render::probe_experimental_custom_ui_lifecycle(
            &self.repository,
            &selection.path,
            &selection.sha256,
            &parameters,
        ) {
            Ok(report) => {
                self.status = "Custom UI lifecycle completed safely.".into();
                self.report = serde_json::to_string_pretty(&report).unwrap_or_default();
            }
            Err(error) => {
                self.status = "Custom UI lifecycle failed safely.".into();
                self.report = error.to_string();
            }
        }
    }

    pub(super) fn probe_custom_ui_idle(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        self.status = "Dispatching one custom UI idle event...".into();
        let parameters = parameters_for_native_action(&self.parameters, &self.parameter_defaults);
        match aexcompat_broker::image_render::probe_experimental_custom_ui_idle(
            &self.repository,
            &selection.path,
            &selection.sha256,
            &parameters,
        ) {
            Ok(report) => {
                self.status = "Custom UI idle lifecycle completed safely.".into();
                self.report = serde_json::to_string_pretty(&report).unwrap_or_default();
            }
            Err(error) => {
                self.status = "Custom UI idle event failed safely.".into();
                self.report = error.to_string();
            }
        }
    }

    pub(super) fn probe_custom_ui_keydown(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        self.status = "Dispatching one custom UI key event...".into();
        let parameters = parameters_for_native_action(&self.parameters, &self.parameter_defaults);
        match aexcompat_broker::image_render::probe_experimental_custom_ui_keydown(
            &self.repository,
            &selection.path,
            &selection.sha256,
            self.custom_ui_click_point,
            self.custom_ui_keycode,
            self.custom_ui_key_modifiers,
            &parameters,
        ) {
            Ok(report) => {
                self.status = "Custom UI key lifecycle completed safely.".into();
                self.report = serde_json::to_string_pretty(&report).unwrap_or_default();
            }
            Err(error) => {
                self.status = "Custom UI key event failed safely.".into();
                self.report = error.to_string();
            }
        }
    }

    pub(super) fn probe_custom_ui_mouse_exited(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        self.status = "Dispatching a Layer/Comp custom UI mouse-exited event...".into();
        let parameters = parameters_for_native_action(&self.parameters, &self.parameter_defaults);
        match aexcompat_broker::image_render::probe_experimental_custom_ui_mouse_exited(
            &self.repository,
            &selection.path,
            &selection.sha256,
            &parameters,
        ) {
            Ok(report) => {
                self.status = "Custom UI mouse-exited lifecycle completed safely.".into();
                self.report = serde_json::to_string_pretty(&report).unwrap_or_default();
            }
            Err(error) => {
                self.status = "Custom UI mouse-exited event failed safely.".into();
                self.report = error.to_string();
            }
        }
    }

    pub(super) fn probe_custom_ui_click(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        self.status = "Dispatching an isolated custom UI click event...".into();
        let parameters = parameters_for_native_action(&self.parameters, &self.parameter_defaults);
        match aexcompat_broker::image_render::probe_experimental_custom_ui_click(
            &self.repository,
            &selection.path,
            &selection.sha256,
            self.custom_ui_click_point,
            self.custom_ui_click_color,
            &parameters,
        ) {
            Ok(report) => {
                self.status = "Custom UI click changed the effect value safely.".into();
                self.report = serde_json::to_string_pretty(&report).unwrap_or_default();
                self.apply_custom_ui_click_to_render = true;
                self.apply_custom_ui_draw_to_render = false;
            }
            Err(error) => {
                self.status = "Custom UI click failed safely.".into();
                self.report = error.to_string();
            }
        }
    }

    pub(super) fn probe_custom_ui_drag(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        self.status = "Dispatching a bounded custom UI drag sequence...".into();
        let parameters = parameters_for_native_action(&self.parameters, &self.parameter_defaults);
        match aexcompat_broker::image_render::probe_experimental_custom_ui_drag(
            &self.repository,
            &selection.path,
            &selection.sha256,
            self.custom_ui_click_point,
            self.custom_ui_drag_end,
            self.custom_ui_drag_steps,
            &parameters,
        ) {
            Ok(report) => {
                self.status = "Custom UI drag sequence completed safely.".into();
                self.report = serde_json::to_string_pretty(&report).unwrap_or_default();
            }
            Err(error) => {
                self.status = "Custom UI drag failed safely.".into();
                self.report = error.to_string();
            }
        }
    }
}
