use super::super::preflight::{
    AdjacentImportDiscovery, DispatchIdentity, Selection, SessionDependency,
    aggregate_missing_suites, decode_sha256, discover_adjacent_imports, load_diagnostic_history,
    persist_preflight_warnings, read_bounded_pe,
};
use super::super::render_contract::{
    ParameterInspectionState, TaskKind, apply_typed_assignments, compare_images,
    typed_request_document, typed_request_host_context, typed_request_timing,
};
use super::super::viewer::{is_supported_input_image, load_preview};
use super::{HarnessApp, canonical_runtime_dependency_root};
use eframe::egui;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

impl HarnessApp {
    pub(super) fn accept_adjacent_discovery(&mut self, discovery: AdjacentImportDiscovery) {
        self.dependencies = discovery.dependencies;
        self.preflight_warnings = discovery.warnings;
        let unresolved = self
            .preflight_warnings
            .iter()
            .map(|warning| warning.basename.clone())
            .collect::<Vec<_>>();
        self.runtime_dependency_roots = match
            aexcompat_broker::installed_runtime_roots::matching_registered_runtime_roots(&unresolved)
        {
            aexcompat_broker::installed_runtime_roots::RegisteredRuntimeLookup::Found(found) => {
                let admitted = found
                    .into_iter()
                    .map(|(basename, roots)| {
                        (
                            basename,
                            roots
                                .into_iter()
                                .filter_map(|path| canonical_runtime_dependency_root(&path).ok())
                                .collect(),
                        )
                    })
                    .collect();
                aexcompat_broker::installed_runtime_roots::unique_runtime_roots(admitted, 15)
            }
            aexcompat_broker::installed_runtime_roots::RegisteredRuntimeLookup::IndexTruncated => {
                self.diagnostic_warning = Some(
                    "Registered runtime index exceeded its safety bound; no partial runtime roots were admitted. Restart after narrowing registered install roots."
                        .to_owned(),
                );
                Vec::new()
            }
        };
        let Some(selection) = self.selection.as_ref() else {
            return;
        };
        let identity = DispatchIdentity {
            sha256: selection.sha256.clone(),
            size: selection.size,
        };
        {
            if let Err(error) =
                persist_preflight_warnings(&self.repository, &identity, &self.preflight_warnings)
            {
                self.diagnostic_warning = Some(format!("Diagnostic save warning: {error}"));
            }
        }
        self.diagnostic_history = load_diagnostic_history(&self.repository, &identity.sha256);
        self.missing_suite_aggregate = aggregate_missing_suites(&self.repository);
    }

    pub(super) fn reset_and_choose_aex(&mut self) {
        // The selection is gone the moment the reset starts; the resident
        // worker for it must not outlive a cancelled or failed re-pick.
        self.close_selected_aex();
        self.choose_aex();
    }

    fn choose_aex(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("After Effects plug-in", &["aex"])
            .pick_file()
        else {
            return;
        };
        self.choose_aex_path(path);
    }

    pub(in crate::windows) fn choose_aex_path(&mut self, path: PathBuf) {
        self.status = "Computing AEX identity...".into();
        self.spawn(move || {
            let bytes = read_bounded_pe(&path)?;
            let hash = format!("{:X}", Sha256::digest(&bytes));
            Ok((
                format!("{}\n{}\n{}", path.display(), bytes.len(), hash),
                None,
            ))
        });
        self.task_kind = TaskKind::IdentifyAex;
    }

    pub(super) fn add_dependency(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Windows dependency", &["dll"])
            .pick_file()
        else {
            return;
        };
        match read_bounded_pe(&path) {
            Ok(bytes) => {
                let key = path.to_string_lossy().to_lowercase();
                if self
                    .dependencies
                    .iter()
                    .any(|item| item.path.to_string_lossy().to_lowercase() == key)
                {
                    self.status = "That dependency DLL is already listed.".into();
                    return;
                }
                self.dependencies.push(SessionDependency {
                    path,
                    size: bytes.len() as u64,
                    sha256: format!("{:X}", Sha256::digest(&bytes)),
                    origin: crate::mac_gui_support::DependencyOrigin::Manual,
                });
                match self.approve_session() {
                    Ok(()) => self.status = "Dependency manifest refreshed.".into(),
                    Err(error) => {
                        self.invalidate_session_approval("Dependency manifest validation failed.");
                        self.report = error;
                    }
                }
            }
            Err(error) => {
                self.status = "Dependency DLL could not be read.".into();
                self.report = error.to_string();
            }
        }
    }

    pub(super) fn invalidate_effect_controls_for_dependency_change(&mut self) {
        self.close_live_session();
        self.parameters.clear();
        self.parameter_defaults.clear();
        self.collapsed_groups.clear();
        self.custom_ui_surfaces.clear();
        self.pending_custom_ui_draw = None;
        self.parameter_inspection_state = if self.selection.is_some() {
            ParameterInspectionState::Failed
        } else {
            ParameterInspectionState::NotSelected
        };
        self.audio_effect_only = false;
        self.smart_render = false;
        self.smart_render_advertised = None;
        self.smart_render_capability = None;
        self.smart_render_manual_override = false;
        self.pending_parameter_slot = None;
        self.pending_live_render = false;
        self.live_render_due = None;
        self.render_after_parameter_change = false;
        self.invalidate_render_output();
    }

    pub(super) fn invalidate_session_approval(&mut self, status: &str) {
        self.session_approved = false;
        self.approval_check = false;
        self.approved_dependencies.clear();
        self.status = status.into();
        self.close_live_session();
    }

    pub(super) fn approve_session(&mut self) -> Result<(), String> {
        // Every dependency-set change funnels through re-approval; the
        // resident worker still holds the previous approved set and must not
        // idle past it, so close eagerly rather than lazily at the next
        // render.
        self.close_live_session();
        let selection = self.selection.as_ref().ok_or("No AEX is selected")?;
        let main = aexcompat_broker::secure_image_dispatch::ApprovedImageArtifact {
            path: selection.path.clone(),
            expected_sha256: decode_sha256(&selection.sha256)?,
            expected_size: selection.size,
        };
        let dependencies = self
            .dependencies
            .iter()
            .map(|item| {
                serde_json::json!({
                    "path": item.path,
                    "basename": item.path.file_name().and_then(|name| name.to_str()).unwrap_or(""),
                    "sha256": item.sha256,
                    "size": item.size,
                })
            })
            .collect::<Vec<_>>();
        let json = serde_json::to_vec(&serde_json::json!({
            "schema_version": 1,
            "dependencies": dependencies,
        }))
        .map_err(|error| error.to_string())?;
        let manifest =
            aexcompat_broker::session_dependency_manifest::parse_and_validate(&json, &main)
                .map_err(|error| error.to_string())?;
        self.approved_dependencies = manifest.into_approved_image_artifacts();
        self.session_approved = true;
        Ok(())
    }

    pub(super) fn choose_input(&mut self, ctx: &egui::Context) {
        let selected = rfd::FileDialog::new()
            .add_filter(
                "Image",
                &["png", "jpg", "jpeg", "bmp", "tif", "tiff", "webp"],
            )
            .pick_file();
        let Some(path) = selected else {
            return;
        };
        self.load_input_path(ctx, path);
    }

    pub(in crate::windows) fn load_input_path(&mut self, ctx: &egui::Context, path: PathBuf) {
        match load_preview(ctx, "input", &path) {
            Ok(preview) => {
                self.input_image = Some(path);
                self.input_preview = Some(preview);
                self.invalidate_render_output();
                self.status = "Input image loaded. Ready to render.".into();
                self.start_live_render_if_ready();
            }
            Err(error) => {
                self.status = "Input image could not be decoded.".into();
                self.report = error;
            }
        }
    }

    pub(super) fn accept_dropped_input(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|input| input.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        if self.busy {
            self.status = "Image drop ignored while a native task is running.".into();
            return;
        }
        let Some(path) =
            crate::shared_ui::single_supported_dropped_path(&dropped, is_supported_input_image)
        else {
            self.status = "Drop exactly one supported image file.".into();
            return;
        };
        self.load_input_path(ctx, path);
    }

    pub(super) fn start_live_render_if_ready(&mut self) {
        if self.live_render && self.current_image_render_ready() {
            self.quick_render();
            self.viewer_mode = 1;
        }
    }

    pub(super) fn choose_audio_input(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Mono float32 LE audio", &["f32"])
            .pick_file()
        else {
            return;
        };
        self.audio_input = Some(path);
        self.status = "Audio input selected. Ready to render.".into();
    }

    pub(super) fn choose_reference(&mut self, ctx: &egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter(
                "AE reference image",
                &["png", "jpg", "jpeg", "bmp", "tif", "tiff", "webp"],
            )
            .pick_file()
        else {
            return;
        };
        match load_preview(ctx, "reference", &path) {
            Ok(preview) => {
                self.reference_image = Some(path);
                self.reference_preview = Some(preview);
                if self.preview.is_some() && self.output_image.is_none() && !self.busy {
                    self.quick_render();
                } else {
                    self.refresh_pixel_comparison();
                }
                self.status = "AE reference image loaded.".into();
            }
            Err(error) => {
                self.status = "AE reference image could not be decoded.".into();
                self.report = error;
            }
        }
    }

    pub(super) fn load_debug_request(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("AEXCompat debug request", &["json"])
            .pick_file()
        else {
            return;
        };
        let result = (|| {
            let bytes = fs::read(&path).map_err(|error| error.to_string())?;
            if bytes.len() > aexcompat_broker::parameter_limits::MAX_PARAMETER_DOCUMENT_BYTES {
                return Err("assignment document exceeds parameter document size limit".to_owned());
            }
            let document: serde_json::Value =
                serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
            let timing = typed_request_timing(&document)?;
            let mut parameters = self.parameters.clone();
            apply_typed_assignments(&mut parameters, &document, Some(path.as_path()))?;
            let host_context = typed_request_host_context(&document)?;
            Ok((parameters, timing, host_context))
        })();
        match result {
            Ok((parameters, timing, host_context)) => {
                self.parameters = parameters;
                self.host_context = host_context;
                self.frame = timing.current_time / timing.time_step;
                self.frames_per_second = timing.time_scale;
                self.frame_time_step = timing.time_step;
                self.duration_frames = timing.total_time / timing.time_step;
                self.status = format!("Loaded debug request: {}", path.display());
            }
            Err(error) => {
                self.status = "Debug request was rejected without changing controls.".into();
                self.report = error;
            }
        }
    }

    pub(super) fn save_debug_request(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("AEXCompat debug request", &["json"])
            .set_file_name("aex-debug-request.json")
            .save_file()
        else {
            return;
        };
        let document = typed_request_document(
            &self.parameters,
            self.frame,
            self.frames_per_second,
            self.frame_time_step,
            self.duration_frames,
            self.host_context.as_ref(),
        );
        match serde_json::to_vec_pretty(&document)
            .map_err(|error| error.to_string())
            .and_then(|bytes| fs::write(&path, bytes).map_err(|error| error.to_string()))
        {
            Ok(()) => self.status = format!("Saved debug request: {}", path.display()),
            Err(error) => {
                self.status = "Debug request could not be saved.".into();
                self.report = error;
            }
        }
    }

    pub(super) fn refresh_pixel_comparison(&mut self) {
        self.pixel_comparison = match (&self.reference_image, &self.output_image) {
            (Some(reference), Some(output)) => Some(compare_images(reference, output)),
            _ => None,
        };
    }

    pub(in crate::windows) fn refresh_aex(&mut self) {
        let Some(selected) = &self.selection else {
            return;
        };
        let path = selected.path.clone();
        let previous_hash = selected.sha256.clone();
        match read_bounded_pe(&path) {
            Ok(bytes) => {
                let hash = format!("{:X}", Sha256::digest(&bytes));
                let metadata = fs::metadata(&path).ok();
                let identity_changed = hash != previous_hash;
                if identity_changed {
                    // Do not keep a worker holding the previous build alive.
                    self.close_live_session();
                }
                self.selection = Some(Selection {
                    path: path.clone(),
                    size: bytes.len() as u64,
                    sha256: hash,
                    modified: metadata.and_then(|value| value.modified().ok()),
                });
                self.selection_stale = false;
                self.parameters.clear();
                self.parameter_defaults.clear();
                self.collapsed_groups.clear();
                self.custom_ui_surfaces.clear();
                self.pending_custom_ui_draw = None;
                self.audio_input = None;
                self.audio_effect_only = false;
                self.smart_render = false;
                self.smart_render_advertised = None;
                self.smart_render_capability = None;
                self.smart_render_manual_override = false;
                self.host_context = None;
                self.output_image = None;
                self.preview = None;
                if identity_changed {
                    self.approved_dependencies.clear();
                    match discover_adjacent_imports(&path) {
                        Ok(discovery) => {
                            self.accept_adjacent_discovery(discovery);
                            match self.approve_session() {
                                Ok(()) => {
                                    self.inspect_after_refresh = true;
                                    self.status =
                                        "Rebuilt AEX identity and dependencies refreshed.".into();
                                }
                                Err(error) => {
                                    self.invalidate_session_approval(
                                        "Rebuilt dependency manifest validation failed.",
                                    );
                                    self.report = error;
                                }
                            }
                        }
                        Err(error) => {
                            self.invalidate_session_approval(
                                "Rebuilt dependency discovery failed safely.",
                            );
                            self.report = error;
                        }
                    }
                } else {
                    self.inspect_after_refresh = true;
                    self.parameter_inspection_state = ParameterInspectionState::Loading;
                    self.status = "AEX identity is unchanged; reloading Effect Controls.".into();
                }
            }
            Err(error) => {
                self.status = "Could not reload the selected AEX.".into();
                self.report = error.to_string();
            }
        }
    }

    pub(in crate::windows) fn check_selected_identity(&mut self) {
        if self.last_identity_check.elapsed() < Duration::from_millis(500) {
            return;
        }
        self.last_identity_check = Instant::now();
        let Some(selected) = &self.selection else {
            return;
        };
        let Ok(metadata) = fs::metadata(&selected.path) else {
            self.selection_stale = true;
            self.status = "Selected AEX is unavailable. Reload after the build finishes.".into();
            self.close_live_session();
            return;
        };
        let modified = metadata.modified().ok();
        let hash_changed = read_bounded_pe(&selected.path).map_or(true, |bytes| {
            !format!("{:X}", Sha256::digest(bytes)).eq_ignore_ascii_case(&selected.sha256)
        });
        if metadata.len() != selected.size || modified != selected.modified || hash_changed {
            if !self.selection_stale {
                self.status =
                    "AEX build changed. Reload its identity before native execution.".into();
            }
            self.selection_stale = true;
            self.session_approved = false;
            self.approved_dependencies.clear();
            // The resident worker still holds the previous build; a rebuilt
            // AEX must go through a fresh session open.
            self.close_live_session();
        }
        if self.dependencies.iter().any(|dependency| {
            read_bounded_pe(&dependency.path).map_or(true, |bytes| {
                bytes.len() as u64 != dependency.size
                    || !format!("{:X}", Sha256::digest(&bytes))
                        .eq_ignore_ascii_case(&dependency.sha256)
            })
        }) {
            self.invalidate_session_approval(
                "A dependency DLL changed. Re-add it and approve the session again.",
            );
        }
    }
}
