#[cfg(windows)]
use super::super::live_session::{
    LiveCommand, LiveRenderRequest, LiveSessionHandle, spawn_live_session_thread,
};
use super::super::live_session::{
    interactive_selection_failure, selected_interactive_session_selection,
};
#[cfg(windows)]
use super::super::preflight::DispatchIdentity;
use super::super::render_contract::TaskKind;
use super::super::render_contract::{render_timing, run_effect_matrix};
use super::super::ui::{AexUiKit, UiLanguage};
use super::{HarnessApp, approved_dependency_search_dirs, parameters_for_native_action};
use crate::shared_ui::AegpRoundtripAction;
use eframe::egui;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::sync::mpsc;
use std::time::SystemTime;

pub(in crate::windows) type AegpRoundtripDispatch =
    fn(&Path, &Path, &str) -> std::io::Result<serde_json::Value>;

#[derive(Clone, Copy)]
pub(in crate::windows) struct AegpRoundtripSpec {
    pub(in crate::windows) operation: &'static str,
    pub(in crate::windows) dispatch: AegpRoundtripDispatch,
}

impl AegpRoundtripAction {
    pub(in crate::windows) fn spec(self) -> AegpRoundtripSpec {
        match self {
            Self::Keyframes => AegpRoundtripSpec {
                operation: "dispatch_aegp_keyframe_roundtrip",
                dispatch:
                    aexcompat_broker::image_render::dispatch_experimental_aegp_keyframe_roundtrip,
            },
            Self::Seek => AegpRoundtripSpec {
                operation: "dispatch_aegp_seek_roundtrip",
                dispatch: aexcompat_broker::image_render::dispatch_experimental_aegp_seek_roundtrip,
            },
            Self::Trim => AegpRoundtripSpec {
                operation: "dispatch_aegp_trim_roundtrip",
                dispatch: aexcompat_broker::image_render::dispatch_experimental_aegp_trim_roundtrip,
            },
            Self::LayerSwitches => AegpRoundtripSpec {
                operation: "dispatch_aegp_switch_roundtrip",
                dispatch:
                    aexcompat_broker::image_render::dispatch_experimental_aegp_switch_roundtrip,
            },
        }
    }

    pub(in crate::windows) fn status(self) -> &'static str {
        match self {
            Self::Keyframes => "Running the AEGP keyframe roundtrip in isolation...",
            Self::Seek => "Running the AEGP current-time roundtrip in isolation...",
            Self::Trim => "Running the AEGP layer-trim roundtrip in isolation...",
            Self::LayerSwitches => "Running the AEGP layer-switch roundtrip in isolation...",
        }
    }
}

pub(in crate::windows) fn show_aegp_roundtrip_actions(
    ui: &mut egui::Ui,
    busy: bool,
    ui_kit: &AexUiKit,
) -> (
    Option<AegpRoundtripAction>,
    Vec<(AegpRoundtripAction, egui::Rect)>,
) {
    let (responses, clicked) = crate::shared_ui::show_aegp_actions(
        ui,
        busy,
        ui_kit.language == UiLanguage::Japanese,
        crate::shared_ui::BackendCapability::Available,
    );
    (
        clicked,
        responses
            .into_iter()
            .map(|(action, response)| (action, response.rect))
            .collect(),
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::windows) enum GuiRenderRoute {
    AudioSidecar,
    ResidentSession,
    AutoOpenClWithCpuFallback,
    ExplicitOpenCl,
    IsolatedWorker,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::windows) struct GuiRenderRouteInput {
    pub(in crate::windows) windows_host: bool,
    pub(in crate::windows) smart: bool,
    pub(in crate::windows) gpu_render_f32_advertised: bool,
    pub(in crate::windows) gpu_backend: aexcompat_broker::image_render::RenderGpuBackend,
    pub(in crate::windows) has_audio_sidecar: bool,
    pub(in crate::windows) has_host_context: bool,
    pub(in crate::windows) has_custom_ui_action: bool,
    pub(in crate::windows) has_layer_parameter: bool,
}

pub(in crate::windows) fn select_gui_render_route(input: GuiRenderRouteInput) -> GuiRenderRoute {
    use aexcompat_broker::image_render::RenderGpuBackend;

    if input.has_audio_sidecar {
        return GuiRenderRoute::AudioSidecar;
    }
    let resident_eligible = input.windows_host
        && !input.has_host_context
        && !input.has_custom_ui_action
        && !input.has_layer_parameter;
    if resident_eligible
        && (input.gpu_backend == RenderGpuBackend::Auto
            || (input.smart && input.gpu_backend == RenderGpuBackend::OpenCl))
    {
        return GuiRenderRoute::ResidentSession;
    }
    if input.smart && input.gpu_backend == RenderGpuBackend::OpenCl {
        return GuiRenderRoute::ExplicitOpenCl;
    }
    if input.windows_host
        && input.smart
        && input.gpu_backend == RenderGpuBackend::Auto
        && input.gpu_render_f32_advertised
    {
        return GuiRenderRoute::AutoOpenClWithCpuFallback;
    }
    GuiRenderRoute::IsolatedWorker
}

pub(in crate::windows) fn should_fallback_auto_opencl_error(error: &std::io::Error) -> bool {
    if matches!(
        error.kind(),
        std::io::ErrorKind::AlreadyExists
            | std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::PermissionDenied
    ) {
        return false;
    }
    !error.to_string().contains("frame_deadline")
}

fn run_auto_opencl_with_cpu_fallback<FOpenCl, FCpu>(
    requested_pixel_format: aexcompat_broker::image_render::RenderPixelFormat,
    run_opencl: FOpenCl,
    run_cpu: FCpu,
) -> std::io::Result<serde_json::Value>
where
    FOpenCl: FnOnce() -> std::io::Result<serde_json::Value>,
    FCpu: FnOnce() -> std::io::Result<serde_json::Value>,
{
    match run_opencl() {
        Ok(mut report) => {
            if requested_pixel_format != aexcompat_broker::image_render::RenderPixelFormat::Argb32f
                && let Some(object) = report.as_object_mut()
            {
                let requested_name = match requested_pixel_format {
                    aexcompat_broker::image_render::RenderPixelFormat::Argb8 => "argb8",
                    aexcompat_broker::image_render::RenderPixelFormat::Argb16 => "argb16",
                    aexcompat_broker::image_render::RenderPixelFormat::Argb32f => "argb32f",
                };
                object.insert(
                    "auto_gpu_promoted_from_pixel_format".into(),
                    serde_json::json!(requested_name),
                );
            }
            Ok(report)
        }
        Err(opencl_error) => {
            if !should_fallback_auto_opencl_error(&opencl_error) {
                return Err(opencl_error);
            }
            let mut cpu_report = run_cpu().map_err(|cpu_error| {
                std::io::Error::new(
                    cpu_error.kind(),
                    format!("{cpu_error} (after auto-OpenCL fallback: {opencl_error})"),
                )
            })?;
            if let Some(object) = cpu_report.as_object_mut() {
                object.insert(
                    "auto_gpu_fallback_reason".into(),
                    serde_json::json!(opencl_error.to_string()),
                );
            }
            Ok(cpu_report)
        }
    }
}

impl HarnessApp {
    pub(in crate::windows) fn render_to(&mut self, output: PathBuf) {
        self.render_to_with_mode(output, true);
    }

    fn render_to_with_mode(&mut self, output: PathBuf, write_output_png: bool) {
        if !self.chain_edit_ready() {
            return;
        }
        self.save_active_effect();
        if self.uses_chain_renderer() {
            self.render_chain_to(output);
            return;
        }
        if !self.session_approved || self.selection_stale {
            self.status =
                "Render blocked: the selected AEX session is not approved or is stale.".into();
            self.report =
                "reload Effect Controls and approve the current AEX identity before rendering"
                    .into();
            return;
        }
        let Some((plugin_path, hash, selection_size)) = self.selection.as_ref().map(|selection| {
            (
                selection.path.clone(),
                selection.sha256.clone(),
                selection.size,
            )
        }) else {
            return;
        };
        // Only the Windows resident session records the selected size.
        #[cfg(not(windows))]
        let _ = selection_size;
        let Some(input) = self.input_image.clone() else {
            return;
        };
        let Some(capability) = self.smart_render_capability else {
            self.status =
                "Render blocked: no valid SmartFX/classic capability inspection is available."
                    .into();
            self.report = "render capability is missing, malformed, or stale; reload Effect Controls before rendering".into();
            return;
        };
        // A render attempt owns the output state. Once inputs or controls
        // request a new frame, the previous frame is no longer authoritative.
        let preserve_compare = self.viewer_mode == 2 && self.input_preview.is_some();
        #[cfg(windows)]
        let kept_preview = (!write_output_png).then(|| self.preview.take()).flatten();
        self.clear_render_output();
        self.viewer_mode = if preserve_compare { 2 } else { 1 };
        let interactive_selection = match selected_interactive_session_selection(
            capability,
            self.smart_render,
            self.smart_render_manual_override,
        ) {
            Ok(selection) => selection,
            Err(error) => {
                self.status =
                    "Render blocked: selected path is unsupported by the inspected AEX.".into();
                self.report = error;
                return;
            }
        };
        if let Some(worker) = crate::worker_backend::missing_render_worker(
            &self.repository,
            interactive_selection.path.is_smart(),
        ) {
            self.status = "Required render worker is missing or unreadable.".into();
            self.report = serde_json::json!({
                "passed": false,
                "error": "required render worker is missing or unreadable",
                "expected_worker": worker,
                "render_path": if interactive_selection.path.is_smart() { "smartfx" } else { "classic" },
                "stage": "ui_render_preflight",
            })
            .to_string();
            return;
        }
        let repository = self.repository.clone();
        let parameters = parameters_for_native_action(&self.parameters, &self.parameter_defaults);
        let host_context = self.host_context.clone();
        let smart = interactive_selection.path.is_smart();
        let pixel_format = self.pixel_format;
        let negotiate_output = self.negotiate_output;
        let gpu_backend = self.gpu_backend;
        let audio_sidecar = self.audio_input.clone();
        let dependencies = self.approved_dependencies.clone();
        let dependency_search_dirs = match approved_dependency_search_dirs(
            &plugin_path,
            &dependencies,
            &self.runtime_dependency_roots,
        ) {
            Ok(roots) => roots,
            Err(error) => {
                self.status = "Render blocked: dependency folders are invalid.".into();
                self.report = error;
                return;
            }
        };
        let custom_ui_action = if self.apply_custom_ui_click_to_render {
            Some(aexcompat_broker::image_render::RenderUiAction::Click {
                point: self.custom_ui_click_point,
                color: self.custom_ui_click_color,
            })
        } else if self.apply_custom_ui_draw_to_render {
            Some(aexcompat_broker::image_render::RenderUiAction::Draw)
        } else {
            None
        };
        let timing = match render_timing(
            self.frame,
            self.duration_frames,
            self.frames_per_second,
            self.frame_time_step,
        ) {
            Ok(timing) => timing,
            Err(error) => {
                self.status = "Render timing is invalid.".into();
                self.report = error;
                return;
            }
        };
        if audio_sidecar.is_some()
            && (smart
                || pixel_format != aexcompat_broker::image_render::RenderPixelFormat::Argb8
                || host_context.is_some()
                || custom_ui_action.is_some())
        {
            self.status = "Audio sidecar requires plain classic ARGB8 rendering.".into();
            self.report = "Disable SmartFX, deep color, mask/spatial/render context, and custom UI actions before rendering with audio.".into();
            return;
        }
        if audio_sidecar.is_some()
            && (!dependencies.is_empty() || !self.runtime_dependency_roots.is_empty())
        {
            self.status =
                "Dependency DLLs or runtime folders are not supported by the audio-sidecar render path.".into();
            self.report =
                "Remove dependencies and runtime folders or disable the audio sidecar before rendering.".into();
            return;
        }
        let route = select_gui_render_route(GuiRenderRouteInput {
            windows_host: cfg!(windows),
            smart,
            gpu_render_f32_advertised: capability.gpu_render_f32_advertised(),
            gpu_backend,
            has_audio_sidecar: audio_sidecar.is_some(),
            has_host_context: host_context.is_some(),
            has_custom_ui_action: custom_ui_action.is_some(),
            has_layer_parameter: parameters.iter().any(|parameter| parameter.kind == "layer"),
        });
        // The resident-session selector path follows the existing inspection
        // result and explicit GUI override.  SmartFX-capable AEXes must open a
        // Smart session: routing them through Classic RENDER can yield a
        // no-op frame that looks successful (#606). The session transport is
        // Windows-only; other targets always render one-shot.
        #[cfg(not(windows))]
        let _ = write_output_png;
        #[cfg(windows)]
        if route == GuiRenderRoute::ResidentSession {
            let identity = DispatchIdentity {
                sha256: hash.clone(),
                size: selection_size,
            };
            let diagnostic_eligible = self.selection.is_some() && write_output_png;
            let preview_downsample = if write_output_png {
                1
            } else {
                match self.preview_resolution {
                    1 => 2,
                    2 => 4,
                    _ => 1,
                }
            };
            let (respond, receiver) = mpsc::channel();
            let auto_opencl = smart
                && gpu_backend == aexcompat_broker::image_render::RenderGpuBackend::Auto
                && capability.gpu_render_f32_advertised();
            let request = LiveRenderRequest {
                repository,
                plugin_path,
                plugin_sha256: hash,
                dependencies,
                dependency_search_dirs,
                parameters,
                selection: interactive_selection,
                input_path: input,
                timing,
                pixel_format,
                gpu_backend,
                auto_opencl,
                output,
                write_output_png,
                preview_downsample,
                respond,
                identity,
                diagnostic_eligible,
            };
            if self.live_session.is_none() {
                let (sender, commands) = mpsc::channel();
                spawn_live_session_thread(commands);
                self.live_session = Some(LiveSessionHandle { sender });
            }
            let sent = self
                .live_session
                .as_ref()
                .expect("session handle just ensured")
                .sender
                .send(LiveCommand::Render(Box::new(request)));
            if sent.is_ok() {
                self.preview = kept_preview;
                self.status = "Rendering through the resident session...".into();
                self.rendering = true;
                self.receiver = Some(receiver);
                self.busy = true;
                self.task_kind = TaskKind::Generic;
                return;
            }
            // The session thread is gone; drop the handle so the next render
            // starts a fresh one. Nothing rendered on this attempt.
            self.live_session = None;
            self.status = "The session thread had exited; press Render to retry.".into();
            return;
        }
        self.status = "Rendering in an isolated worker...".into();
        self.rendering = true;
        self.spawn_native("render_image", move || {
            let report = match route {
                GuiRenderRoute::AudioSidecar => {
                    let audio = audio_sidecar.expect("audio sidecar checked by route");
                    aexcompat_broker::image_render::render_experimental_image_with_audio_sidecar(
                        &repository,
                        &plugin_path,
                        &hash,
                        &input,
                        &audio,
                        &output,
                        &parameters,
                        timing,
                    )
                }
                GuiRenderRoute::ExplicitOpenCl => {
                    // The explicit OpenCL GUI choice uses the same active-driver
                    // policy and authenticated preflight as the shipping CLI (at
                    // 32-bit float as required by PF_Cmd_SMART_RENDER_GPU). An
                    // unavailable/ambiguous driver fails explicitly; it never
                    // becomes a policy-free GPU launch or a silent CPU success.
                    crate::worker_backend::render_experimental_image_with_auto_opencl_policy(
                        &repository,
                        &plugin_path,
                        &hash,
                        &input,
                        &output,
                        &parameters,
                        timing,
                        host_context.as_ref(),
                        custom_ui_action,
                        dependencies,
                        dependency_search_dirs,
                    )
                }
                GuiRenderRoute::AutoOpenClWithCpuFallback => {
                    // GPU-capable SmartFX plug-ins (PF_OutFlag2_SUPPORTS_GPU_RENDER_F32,
                    // e.g. Fast Grain.aex) require GPU acceleration on Windows. Try the
                    // shipping authenticated OpenCL route first, and fall back explicitly
                    // to CPU unless the error is a caller/filesystem/deadline failure.
                    let opencl_dependencies = dependencies.clone();
                    let opencl_search_dirs = dependency_search_dirs.clone();
                    run_auto_opencl_with_cpu_fallback(
                        pixel_format,
                        || {
                            crate::worker_backend::render_experimental_image_with_auto_opencl_policy(
                                &repository,
                                &plugin_path,
                                &hash,
                                &input,
                                &output,
                                &parameters,
                                timing,
                                host_context.as_ref(),
                                custom_ui_action,
                                opencl_dependencies,
                                opencl_search_dirs,
                            )
                        },
                        || {
                            crate::worker_backend::render_experimental_image_with_approved_dependencies_and_search_dirs(
                                &repository,
                                &plugin_path,
                                &hash,
                                &input,
                                &output,
                                &parameters,
                                timing,
                                smart,
                                pixel_format,
                                host_context.as_ref(),
                                custom_ui_action,
                                aexcompat_broker::image_render::RenderGpuBackend::Cpu,
                                dependencies,
                                dependency_search_dirs,
                                negotiate_output,
                            )
                        },
                    )
                }
                GuiRenderRoute::ResidentSession | GuiRenderRoute::IsolatedWorker => {
                    crate::worker_backend::render_experimental_image_with_approved_dependencies_and_search_dirs(
                        &repository,
                        &plugin_path,
                        &hash,
                        &input,
                        &output,
                        &parameters,
                        timing,
                        smart,
                        pixel_format,
                        host_context.as_ref(),
                        custom_ui_action,
                        gpu_backend,
                        dependencies,
                        dependency_search_dirs,
                        negotiate_output,
                    )
                }
            }
            .map_err(|error| interactive_selection_failure(interactive_selection, error.to_string()))?;
            let mut report = report;
            aexcompat_broker::image_render::annotate_interactive_selection(
                &mut report,
                interactive_selection,
            );
            let body = serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?;
            Ok((body, Some(output)))
        });
    }

    pub(super) fn render_and_save(&mut self) {
        let Some(output) = rfd::FileDialog::new()
            .add_filter("PNG", &["png"])
            .set_file_name("aex-output.png")
            .save_file()
        else {
            return;
        };
        self.render_to(output);
    }

    pub(super) fn render_audio_and_save(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let Some(input) = self.audio_input.clone() else {
            return;
        };
        let Some(output) = rfd::FileDialog::new()
            .add_filter("Mono float32 LE audio", &["f32"])
            .set_file_name("aex-output.f32")
            .save_file()
        else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        let parameters = parameters_for_native_action(&self.parameters, &self.parameter_defaults);
        self.status = "Rendering audio in an isolated worker...".into();
        self.spawn_native("render_audio", move || {
            let report = aexcompat_broker::image_render::render_experimental_audio(
                &repository,
                &plugin_path,
                &hash,
                &input,
                &output,
                &parameters,
            )
            .map_err(|error| error.to_string())?;
            let mut report = report;
            report["published_output"] = serde_json::json!(output);
            let body = serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?;
            Ok((body, None))
        });
    }

    pub(super) fn quick_render(&mut self) {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let output = self
            .repository
            .join("target/harness-output")
            .join(format!("render-{nonce}.png"));
        let write_output_png = self.reference_image.is_some();
        self.render_to_with_mode(output, write_output_png);
    }

    pub(super) fn run_compatibility_matrix(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let Some(input) = self.input_image.clone() else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        let parameters = parameters_for_native_action(&self.parameters, &self.parameter_defaults);
        let host_context = self.host_context.clone();
        let timing = match render_timing(
            self.frame,
            self.duration_frames,
            self.frames_per_second,
            self.frame_time_step,
        ) {
            Ok(timing) => timing,
            Err(error) => {
                self.status = "Matrix timing is invalid.".into();
                self.report = error;
                return;
            }
        };
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let output_root = repository
            .join("target/harness-matrix")
            .join(nonce.to_string());
        self.status = "Running six isolated Effect compatibility cases...".into();
        self.matrix_results.clear();
        self.spawn_native("compatibility_matrix", move || {
            let report = run_effect_matrix(
                &repository,
                &plugin_path,
                &hash,
                &input,
                &output_root,
                &parameters,
                timing,
                None,
                host_context.as_ref(),
            );
            let body = serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?;
            Ok((body, None))
        });
    }

    pub(super) fn trigger_button(&mut self, slot: u32) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        let parameters = parameters_for_native_action(&self.parameters, &self.parameter_defaults);
        self.status = format!("Dispatching PF_Cmd_USER_CHANGED_PARAM for slot {slot}...");
        self.spawn_native("user_changed_parameter", move || {
            let report = crate::worker_backend::trigger_experimental_button(
                &repository,
                &plugin_path,
                &hash,
                slot,
                &parameters,
            )
            .map_err(|error| error.to_string())?;
            Ok((
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?,
                None,
            ))
        });
    }

    pub(super) fn initialize_aegp(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = "Initializing AEGP in an isolated worker...".into();
        self.spawn_native("initialize_aegp", move || {
            let report = aexcompat_broker::image_render::initialize_experimental_aegp(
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

    pub(super) fn update_aegp_menu(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = "Dispatching an isolated AEGP update-menu event...".into();
        self.spawn_native("update_aegp_menu", move || {
            let report = aexcompat_broker::image_render::dispatch_experimental_aegp_update_menu(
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

    pub(super) fn dispatch_aegp_idle(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = "Dispatching one isolated AEGP idle event...".into();
        self.spawn_native("dispatch_aegp_idle", move || {
            let report = aexcompat_broker::image_render::dispatch_experimental_aegp_idle(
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

    pub(super) fn dispatch_aegp_command_roundtrip(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = "Dispatching an isolated AEGP command ON/OFF roundtrip...".into();
        self.spawn_native("dispatch_aegp_command_roundtrip", move || {
            let report =
                aexcompat_broker::image_render::dispatch_experimental_aegp_command_roundtrip(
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

    pub(super) fn dispatch_aegp_active_idle_roundtrip(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = "Running AEGP ON / active idle / OFF in isolation...".into();
        self.spawn_native("dispatch_aegp_active_idle_roundtrip", move || {
            let report =
                aexcompat_broker::image_render::dispatch_experimental_aegp_active_idle_roundtrip(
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

    pub(super) fn dispatch_aegp_comp_idle_roundtrip(&mut self) {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = "Running AEGP ON / comp idle / OFF in isolation...".into();
        self.spawn_native("dispatch_aegp_comp_idle_roundtrip", move || {
            let report =
                aexcompat_broker::image_render::dispatch_experimental_aegp_comp_idle_roundtrip(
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

    pub(super) fn dispatch_aegp_roundtrip(&mut self, action: AegpRoundtripAction) {
        self.dispatch_aegp_roundtrip_with(action, action.spec().dispatch);
    }

    pub(in crate::windows) fn dispatch_aegp_roundtrip_with<F>(
        &mut self,
        action: AegpRoundtripAction,
        dispatch: F,
    ) where
        F: FnOnce(&Path, &Path, &str) -> std::io::Result<serde_json::Value> + Send + 'static,
    {
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        self.status = action.status().into();
        self.spawn_native(action.spec().operation, move || {
            let report =
                dispatch(&repository, &plugin_path, &hash).map_err(|error| error.to_string())?;
            Ok((
                serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?,
                None,
            ))
        });
    }

    pub(super) fn dispatch_custom_ui_draw(&mut self, slot: u32, size: [u16; 2]) {
        if self.busy {
            return;
        }
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        let parameters = parameters_for_native_action(&self.parameters, &self.parameter_defaults);
        let entry = self.custom_ui_surfaces.entry(slot).or_default();
        entry.surface_size = size;
        entry.loading = true;
        entry.error = None;
        self.status = "Drawing Custom UI...".into();
        self.spawn_native("custom_ui_interact", move || {
            let result = aexcompat_broker::image_render::render_custom_ui_draw(
                &repository,
                &plugin_path,
                &hash,
                slot,
                size,
                &parameters,
            )
            .map_err(|error| error.to_string())?;
            Ok((
                serde_json::to_string_pretty(&result).map_err(|error| error.to_string())?,
                None,
            ))
        });
        self.task_kind = TaskKind::CustomUiInteract(slot);
    }

    pub(super) fn dispatch_custom_ui_click(&mut self, slot: u32, size: [u16; 2], point: [u16; 2]) {
        if self.busy {
            return;
        }
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        let parameters = parameters_for_native_action(&self.parameters, &self.parameter_defaults);
        let entry = self.custom_ui_surfaces.entry(slot).or_default();
        entry.surface_size = size;
        entry.loading = true;
        entry.error = None;
        self.status = "Dispatching Custom UI click...".into();
        self.spawn_native("custom_ui_interact", move || {
            let result = aexcompat_broker::image_render::dispatch_custom_ui_click(
                &repository,
                &plugin_path,
                &hash,
                slot,
                size,
                point,
                &parameters,
            )
            .map_err(|error| error.to_string())?;
            Ok((
                serde_json::to_string_pretty(&result).map_err(|error| error.to_string())?,
                None,
            ))
        });
        self.task_kind = TaskKind::CustomUiInteract(slot);
    }

    pub(super) fn dispatch_custom_ui_drag(
        &mut self,
        slot: u32,
        size: [u16; 2],
        start: [u16; 2],
        end: [u16; 2],
        steps: u8,
    ) {
        if self.busy {
            return;
        }
        let Some(selection) = &self.selection else {
            return;
        };
        let repository = self.repository.clone();
        let plugin_path = selection.path.clone();
        let hash = selection.sha256.clone();
        let parameters = parameters_for_native_action(&self.parameters, &self.parameter_defaults);
        let entry = self.custom_ui_surfaces.entry(slot).or_default();
        entry.surface_size = size;
        entry.loading = true;
        entry.error = None;
        self.status = "Dispatching Custom UI drag...".into();
        self.spawn_native("custom_ui_interact", move || {
            let result = aexcompat_broker::image_render::dispatch_custom_ui_drag(
                &repository,
                &plugin_path,
                &hash,
                slot,
                size,
                start,
                end,
                steps,
                &parameters,
            )
            .map_err(|error| error.to_string())?;
            Ok((
                serde_json::to_string_pretty(&result).map_err(|error| error.to_string())?,
                None,
            ))
        });
        self.task_kind = TaskKind::CustomUiInteract(slot);
    }
}

#[cfg(test)]
mod render_route_tests {
    use super::*;
    use crate::windows::live_session::{InspectedRenderCapability, inspected_render_capability};
    use aexcompat_broker::image_render::RenderGpuBackend;

    #[test]
    fn inspected_capability_detects_gpu_render_f32_flag() {
        let gpu_report = serde_json::json!({
            "worker_diagnostics": {
                "advertised_out_flags2": 0x0A20_1408_u64,
                "smart_render_advertised": true,
            }
        });
        let gpu_cap = inspected_render_capability(&gpu_report).expect("valid GPU capability");
        assert!(gpu_cap.smart_render_advertised);
        assert!(gpu_cap.gpu_render_f32_advertised());

        let cpu_only = InspectedRenderCapability {
            smart_render_advertised: true,
            out_flags2: 1 << 10,
        };
        assert!(!cpu_only.gpu_render_f32_advertised());
    }

    #[test]
    fn gui_render_route_auto_dispatches_opencl_for_gpu_capable_smartfx_on_windows() {
        let base = GuiRenderRouteInput {
            windows_host: true,
            smart: true,
            gpu_render_f32_advertised: true,
            gpu_backend: RenderGpuBackend::Auto,
            has_audio_sidecar: false,
            has_host_context: false,
            has_custom_ui_action: false,
            has_layer_parameter: false,
        };
        // Windows + GPU-capable SmartFX + Auto -> ResidentSession (with cached OpenCL GPU + CPU fallback)
        assert_eq!(
            select_gui_render_route(base),
            GuiRenderRoute::ResidentSession
        );
        // Host context / custom UI / layer parameter fall back to one-shot AutoOpenClWithCpuFallback for GPU SmartFX
        assert_eq!(
            select_gui_render_route(GuiRenderRouteInput {
                has_host_context: true,
                ..base
            }),
            GuiRenderRoute::AutoOpenClWithCpuFallback
        );
        // Explicit CPU / CUDA / DirectX bypasses resident session and auto-OpenCL
        for backend in [
            RenderGpuBackend::Cpu,
            RenderGpuBackend::Cuda,
            RenderGpuBackend::DirectX,
        ] {
            assert_eq!(
                select_gui_render_route(GuiRenderRouteInput {
                    gpu_backend: backend,
                    ..base
                }),
                GuiRenderRoute::IsolatedWorker
            );
        }
        // Classic (smart = false) never routes to GPU even if bit 25 is set
        assert_eq!(
            select_gui_render_route(GuiRenderRouteInput {
                smart: false,
                ..base
            }),
            GuiRenderRoute::ResidentSession
        );
        assert_eq!(
            select_gui_render_route(GuiRenderRouteInput {
                smart: false,
                gpu_backend: RenderGpuBackend::OpenCl,
                ..base
            }),
            GuiRenderRoute::IsolatedWorker
        );
        // Non-GPU SmartFX on Windows stays on the resident session unless context/UI/layer forces isolated
        assert_eq!(
            select_gui_render_route(GuiRenderRouteInput {
                gpu_render_f32_advertised: false,
                ..base
            }),
            GuiRenderRoute::ResidentSession
        );
        assert_eq!(
            select_gui_render_route(GuiRenderRouteInput {
                gpu_render_f32_advertised: false,
                has_layer_parameter: true,
                ..base
            }),
            GuiRenderRoute::IsolatedWorker
        );
        // Explicit OpenCL uses ResidentSession on Windows when eligible, and ExplicitOpenCl when host context is set or on macOS
        assert_eq!(
            select_gui_render_route(GuiRenderRouteInput {
                gpu_render_f32_advertised: false,
                gpu_backend: RenderGpuBackend::OpenCl,
                ..base
            }),
            GuiRenderRoute::ResidentSession
        );
        assert_eq!(
            select_gui_render_route(GuiRenderRouteInput {
                gpu_render_f32_advertised: false,
                gpu_backend: RenderGpuBackend::OpenCl,
                has_host_context: true,
                ..base
            }),
            GuiRenderRoute::ExplicitOpenCl
        );
        // Non-Windows hosts do not enter Windows auto-OpenCL or resident session
        assert_eq!(
            select_gui_render_route(GuiRenderRouteInput {
                windows_host: false,
                ..base
            }),
            GuiRenderRoute::IsolatedWorker
        );
        // Audio sidecar always selects AudioSidecar
        assert_eq!(
            select_gui_render_route(GuiRenderRouteInput {
                smart: false,
                gpu_render_f32_advertised: false,
                has_audio_sidecar: true,
                ..base
            }),
            GuiRenderRoute::AudioSidecar
        );
    }

    #[test]
    fn auto_opencl_fallback_preserves_provenance_and_errors() {
        use aexcompat_broker::image_render::RenderPixelFormat;

        // OpenCL success records promoted pixel format when requested format was 8 bpc
        let promoted = run_auto_opencl_with_cpu_fallback(
            RenderPixelFormat::Argb8,
            || Ok(serde_json::json!({"gpu_render_dispatched": true})),
            || panic!("CPU fallback must not run when OpenCL succeeds"),
        )
        .expect("OpenCL success");
        assert_eq!(promoted["auto_gpu_promoted_from_pixel_format"], "argb8");

        // OpenCL unavailable falls back to CPU and records fallback reason
        let fallback = run_auto_opencl_with_cpu_fallback(
            RenderPixelFormat::Argb8,
            || Err(std::io::Error::other("no OpenCL ICD")),
            || Ok(serde_json::json!({"gpu_render_dispatched": false})),
        )
        .expect("CPU fallback success");
        assert_eq!(fallback["auto_gpu_fallback_reason"], "no OpenCL ICD");

        // Non-object JSON from CPU fallback is not destroyed
        let non_object = run_auto_opencl_with_cpu_fallback(
            RenderPixelFormat::Argb8,
            || Err(std::io::Error::other("no OpenCL ICD")),
            || Ok(serde_json::json!("raw-status")),
        )
        .expect("non-object preserved");
        assert_eq!(non_object, serde_json::json!("raw-status"));

        // When both OpenCL and CPU fail, both errors are preserved
        let combined = run_auto_opencl_with_cpu_fallback(
            RenderPixelFormat::Argb8,
            || Err(std::io::Error::other("opencl preflight failed")),
            || Err(std::io::Error::other("cpu render failed")),
        )
        .expect_err("combined error");
        let msg = combined.to_string();
        assert!(msg.contains("cpu render failed"));
        assert!(msg.contains("opencl preflight failed"));

        // TimedOut / AlreadyExists / frame_deadline must NOT retry on CPU
        for err in [
            std::io::Error::new(std::io::ErrorKind::AlreadyExists, "output exists"),
            std::io::Error::new(std::io::ErrorKind::TimedOut, "timed out"),
            std::io::Error::other("worker hit frame_deadline"),
        ] {
            let result = run_auto_opencl_with_cpu_fallback(
                RenderPixelFormat::Argb8,
                || Err(err),
                || panic!("CPU fallback must not run for non-fallbackable errors"),
            );
            assert!(result.is_err());
        }
    }
}
