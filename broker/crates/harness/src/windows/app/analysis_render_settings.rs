use super::super::render_contract::render_action_enabled;
use super::HarnessApp;
use super::analysis_panel::analysis_setting_row;
use eframe::egui;
use eframe::egui::{Color32, RichText};

impl HarnessApp {
    pub(super) fn show_analysis_render_settings_section(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
    ) {
        crate::shared_ui::analysis_section_heading(
            ui,
            self.ui_kit.text(
                crate::shared_ui::AnalysisSection::RenderSettings.title(),
                "レンダー設定",
            ),
            self.ui_kit.muted_foreground(),
        );
        analysis_setting_row(
            ui,
            self.ui_kit.text("Render path", "レンダー方式"),
            |ui| {
                let classic_changed = ui
                    .selectable_value(&mut self.smart_render, false, "Classic")
                    .changed();
                let smart_changed = ui
                    .selectable_value(&mut self.smart_render, true, "SmartFX")
                    .changed();
                if classic_changed || smart_changed {
                    // Preserve the pre-resident GUI policy: choosing a
                    // different path is an explicit override, and
                    // changing it always tears down the old worker.
                    self.smart_render_manual_override = self
                        .smart_render_advertised
                        .is_some_and(|advertised| self.smart_render != advertised);
                    self.close_live_session();
                }
                if let Some(advertised) = self.smart_render_advertised {
                    ui.weak(if advertised {
                        "advertised: SmartFX"
                    } else {
                        "advertised: Classic"
                    });
                    if self.smart_render != advertised {
                        ui.colored_label(
                            egui::Color32::from_rgb(230, 180, 60),
                            "unsupported override: render blocked",
                        );
                    }
                }
            },
        );
        analysis_setting_row(ui, self.ui_kit.text("Pixel depth", "色深度"), |ui| {
            use aexcompat_broker::image_render::RenderPixelFormat;
            ui.selectable_value(&mut self.pixel_format, RenderPixelFormat::Argb8, "8 bpc");
            ui.selectable_value(&mut self.pixel_format, RenderPixelFormat::Argb16, "16 bpc");
            ui.selectable_value(
                &mut self.pixel_format,
                RenderPixelFormat::Argb32f,
                "32 bpc float",
            );
        });
        if crate::worker_backend::SUPPORTS_NEGOTIATE_OUTPUT {
            analysis_setting_row(
                ui,
                self.ui_kit.text("Output size", "出力サイズ"),
                |ui| {
                    if ui
                        .checkbox(
                            &mut self.negotiate_output,
                            self.ui_kit
                                .text("Negotiate output size", "出力サイズを交渉"),
                        )
                        .on_hover_text(self.ui_kit.text(
                            "Allow expanding effects to resize the output canvas in the macOS x64 guest.",
                            "macOS の x64 guest で広がる系エフェクトの出力サイズ拡張を許可します。",
                        ))
                        .changed()
                    {
                        self.close_live_session();
                        self.start_live_render_if_ready();
                    }
                },
            );
        }
        analysis_setting_row(
            ui,
            self.ui_kit.text("GPU backend", "GPUバックエンド"),
            |ui| {
                use aexcompat_broker::image_render::RenderGpuBackend;
                ui.selectable_value(&mut self.gpu_backend, RenderGpuBackend::Auto, "Auto");
                ui.selectable_value(&mut self.gpu_backend, RenderGpuBackend::Cuda, "CUDA");
                ui.selectable_value(&mut self.gpu_backend, RenderGpuBackend::OpenCl, "OpenCL");
                ui.selectable_value(&mut self.gpu_backend, RenderGpuBackend::DirectX, "DirectX");
                ui.selectable_value(&mut self.gpu_backend, RenderGpuBackend::Cpu, "CPU");
            },
        );
        analysis_setting_row(
            ui,
            self.ui_kit.text("Frame / duration", "フレーム／長さ"),
            |ui| {
                if ui
                    .add(egui::DragValue::new(&mut self.frame).range(0..=10_000_000))
                    .changed()
                {
                    self.duration_frames = self.duration_frames.max(self.frame.saturating_add(1));
                }
                ui.label(self.ui_kit.text("Duration", "長さ"));
                ui.add(
                    egui::DragValue::new(&mut self.duration_frames)
                        .range(self.frame.saturating_add(1)..=10_000_001),
                );
            },
        );
        analysis_setting_row(ui, self.ui_kit.text("Time base", "時間基準"), |ui| {
            ui.add(egui::DragValue::new(&mut self.frames_per_second).range(1..=1_000_000));
            ui.label(self.ui_kit.text("Frame step:", "フレーム間隔:"));
            ui.add(egui::DragValue::new(&mut self.frame_time_step).range(1..=100_000));
            ui.label(format!(
                "{:.5} fps",
                self.frames_per_second as f64 / self.frame_time_step as f64
            ));
        });
        analysis_setting_row(
            ui,
            self.ui_kit.text("Rate presets", "フレームレート"),
            |ui| {
                for (label, scale, step) in [
                    ("23.976", 24_000, 1_001),
                    ("29.97", 30_000, 1_001),
                    ("59.94", 60_000, 1_001),
                ] {
                    if ui.button(label).clicked() {
                        self.frames_per_second = scale;
                        self.frame_time_step = step;
                    }
                }
            },
        );
        ui.horizontal(|ui| {
            let enabled = self
                .host_context
                .as_ref()
                .and_then(|context| context.spatial)
                .is_some();
            let mut requested = enabled;
            if ui
                .checkbox(
                    &mut requested,
                    self.ui_kit.text("Spatial context", "空間設定"),
                )
                .changed()
            {
                if requested {
                    let context = self.host_context.get_or_insert_with(|| {
                        aexcompat_broker::render_request::HostContext {
                            mask_scene: aexcompat_broker::render_request::MaskScene {
                                masks: Vec::new(),
                            },
                            spatial: None,
                            active_camera: None,
                            scene_layers: Vec::new(),
                            render_environment: None,
                            smart_output_request_rect: None,
                            aux_channels: Vec::new(),
                            alpha_as_coverage_params: Vec::new(),
                        }
                    });
                    context.spatial = Some(aexcompat_broker::render_request::SpatialContext {
                        downsample_x: aexcompat_broker::render_request::RationalScale {
                            numerator: 1,
                            denominator: 1,
                        },
                        downsample_y: aexcompat_broker::render_request::RationalScale {
                            numerator: 1,
                            denominator: 1,
                        },
                        pixel_aspect_ratio: aexcompat_broker::render_request::RationalScale {
                            numerator: 1,
                            denominator: 1,
                        },
                        full_resolution_width: None,
                        full_resolution_height: None,
                        pre_effect_source_origin_x: None,
                        pre_effect_source_origin_y: None,
                    });
                } else if let Some(context) = &mut self.host_context {
                    context.spatial = None;
                    if context.mask_scene.masks.is_empty()
                        && !context.has_authored_scene()
                        && context.render_environment.is_none()
                        && context.smart_output_request_rect.is_none()
                    {
                        self.host_context = None;
                    }
                }
            }
            if enabled {
                for (label, x, y, par) in [
                    ("Full", (1, 1), (1, 1), (1, 1)),
                    ("Half", (1, 2), (1, 2), (1, 1)),
                    ("Quarter", (1, 4), (1, 4), (1, 1)),
                    ("D1/DV NTSC", (1, 1), (1, 1), (10, 11)),
                ] {
                    if ui.button(label).clicked() {
                        if let Some(spatial) = self
                            .host_context
                            .as_mut()
                            .and_then(|context| context.spatial.as_mut())
                        {
                            spatial.downsample_x =
                                aexcompat_broker::render_request::RationalScale {
                                    numerator: x.0,
                                    denominator: x.1,
                                };
                            spatial.downsample_y =
                                aexcompat_broker::render_request::RationalScale {
                                    numerator: y.0,
                                    denominator: y.1,
                                };
                            spatial.pixel_aspect_ratio =
                                aexcompat_broker::render_request::RationalScale {
                                    numerator: par.0,
                                    denominator: par.1,
                                };
                            if let Some((width, height)) = self
                                .input_image
                                .as_ref()
                                .and_then(|path| image::image_dimensions(path).ok())
                            {
                                spatial.full_resolution_width = width
                                    .checked_mul(x.1 as u32)
                                    .and_then(|value| value.checked_div(x.0 as u32));
                                spatial.full_resolution_height = height
                                    .checked_mul(y.1 as u32)
                                    .and_then(|value| value.checked_div(y.0 as u32));
                            }
                        }
                    }
                }
            }
        });
        if let Some(spatial) = self
            .host_context
            .as_mut()
            .and_then(|context| context.spatial.as_mut())
        {
            ui.horizontal(|ui| {
                for (label, ratio) in [
                    (
                        self.ui_kit.text("Downsample X", "ダウンサンプルX"),
                        &mut spatial.downsample_x,
                    ),
                    (
                        self.ui_kit.text("Downsample Y", "ダウンサンプルY"),
                        &mut spatial.downsample_y,
                    ),
                    (
                        self.ui_kit.text("Pixel aspect", "ピクセル縦横比"),
                        &mut spatial.pixel_aspect_ratio,
                    ),
                ] {
                    ui.label(label);
                    ui.add(egui::DragValue::new(&mut ratio.numerator).range(1..=1_000_000));
                    ui.label("/");
                    ui.add(egui::DragValue::new(&mut ratio.denominator).range(1..=1_000_000));
                }
            });
            ui.horizontal(|ui| {
                let mut explicit = spatial.full_resolution_width.is_some()
                    && spatial.full_resolution_height.is_some();
                if ui
                    .checkbox(
                        &mut explicit,
                        self.ui_kit
                            .text("Explicit full-resolution size", "フル解像度を指定"),
                    )
                    .changed()
                {
                    if explicit {
                        let dimensions = self
                            .input_image
                            .as_ref()
                            .and_then(|path| image::image_dimensions(path).ok())
                            .unwrap_or((1, 1));
                        spatial.full_resolution_width = Some(dimensions.0);
                        spatial.full_resolution_height = Some(dimensions.1);
                    } else {
                        spatial.full_resolution_width = None;
                        spatial.full_resolution_height = None;
                    }
                }
                if let (Some(width), Some(height)) = (
                    &mut spatial.full_resolution_width,
                    &mut spatial.full_resolution_height,
                ) {
                    ui.add(egui::DragValue::new(width).range(1..=32768));
                    ui.label("x");
                    ui.add(egui::DragValue::new(height).range(1..=32768));
                }
            });
            ui.horizontal(|ui| {
                let mut explicit = spatial.pre_effect_source_origin_x.is_some()
                    && spatial.pre_effect_source_origin_y.is_some();
                if ui
                    .checkbox(
                        &mut explicit,
                        self.ui_kit
                            .text("Pre-effect source origin", "エフェクト前の原点を指定"),
                    )
                    .changed()
                {
                    if explicit {
                        spatial.pre_effect_source_origin_x = Some(0);
                        spatial.pre_effect_source_origin_y = Some(0);
                    } else {
                        spatial.pre_effect_source_origin_x = None;
                        spatial.pre_effect_source_origin_y = None;
                    }
                }
                if let (Some(x), Some(y)) = (
                    &mut spatial.pre_effect_source_origin_x,
                    &mut spatial.pre_effect_source_origin_y,
                ) {
                    ui.label("X");
                    ui.add(egui::DragValue::new(x).range(-32768..=32768));
                    ui.label("Y");
                    ui.add(egui::DragValue::new(y).range(-32768..=32768));
                }
            });
        }
        ui.horizontal(|ui| {
            let enabled = self
                .host_context
                .as_ref()
                .and_then(|context| context.render_environment)
                .is_some();
            let mut requested = enabled;
            if ui
                .checkbox(
                    &mut requested,
                    self.ui_kit.text("Render environment", "レンダー環境"),
                )
                .changed()
            {
                if requested {
                    let context = self.host_context.get_or_insert_with(|| {
                        aexcompat_broker::render_request::HostContext {
                            mask_scene: aexcompat_broker::render_request::MaskScene {
                                masks: Vec::new(),
                            },
                            spatial: None,
                            active_camera: None,
                            scene_layers: Vec::new(),
                            render_environment: None,
                            smart_output_request_rect: None,
                            aux_channels: Vec::new(),
                            alpha_as_coverage_params: Vec::new(),
                        }
                    });
                    context.render_environment =
                        Some(aexcompat_broker::render_request::RenderEnvironment {
                            quality: aexcompat_broker::render_request::RenderQuality::High,
                            field: aexcompat_broker::render_request::RenderField::Frame,
                            shutter_angle: 0.0,
                            shutter_phase: 0.0,
                        });
                } else if let Some(context) = &mut self.host_context {
                    context.render_environment = None;
                    if context.mask_scene.masks.is_empty()
                        && context.spatial.is_none()
                        && context.smart_output_request_rect.is_none()
                        && !context.has_authored_scene()
                    {
                        self.host_context = None;
                    }
                }
            }
        });
        if let Some(environment) = self
            .host_context
            .as_mut()
            .and_then(|context| context.render_environment.as_mut())
        {
            ui.horizontal(|ui| {
                use aexcompat_broker::render_request::{RenderField, RenderQuality};
                ui.label(self.ui_kit.text("Quality:", "品質:"));
                ui.selectable_value(
                    &mut environment.quality,
                    RenderQuality::Low,
                    self.ui_kit.text("Low", "低"),
                );
                ui.selectable_value(
                    &mut environment.quality,
                    RenderQuality::High,
                    self.ui_kit.text("High", "高"),
                );
                ui.label(self.ui_kit.text("Field:", "フィールド:"));
                ui.selectable_value(
                    &mut environment.field,
                    RenderField::Frame,
                    self.ui_kit.text("Frame", "フレーム"),
                );
                ui.selectable_value(
                    &mut environment.field,
                    RenderField::Upper,
                    self.ui_kit.text("Upper", "上"),
                );
                ui.selectable_value(
                    &mut environment.field,
                    RenderField::Lower,
                    self.ui_kit.text("Lower", "下"),
                );
            });
            ui.horizontal(|ui| {
                ui.label(self.ui_kit.text("Shutter angle:", "シャッター角度:"));
                ui.add(
                    egui::DragValue::new(&mut environment.shutter_angle)
                        .speed(0.01)
                        .range(0.0..=1.0),
                );
                ui.label(self.ui_kit.text("Shutter phase:", "シャッターフェーズ:"));
                ui.add(
                    egui::DragValue::new(&mut environment.shutter_phase)
                        .speed(0.01)
                        .range(-1.0..=1.0),
                );
            });
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !self.busy && !self.parameters.is_empty(),
                    egui::Button::new(
                        self.ui_kit
                            .text("Load debug request...", "デバッグ要求を読込..."),
                    ),
                )
                .clicked()
            {
                self.load_debug_request();
            }
            if ui
                .add_enabled(
                    !self.busy && !self.parameters.is_empty(),
                    egui::Button::new(
                        self.ui_kit
                            .text("Save debug request...", "デバッグ要求を保存..."),
                    ),
                )
                .clicked()
            {
                self.save_debug_request();
            }
        });
        if let Some(mask_count) = self
            .host_context
            .as_ref()
            .map(|context| context.mask_scene.masks.len())
        {
            ui.horizontal(|ui| {
                ui.label(format!("Host mask context: {mask_count} mask(s)"));
                if ui
                    .add_enabled(
                        !self.busy,
                        egui::Button::new(self.ui_kit.text("Clear masks", "マスクを消去")),
                    )
                    .clicked()
                {
                    if let Some(context) = &mut self.host_context {
                        context.mask_scene.masks.clear();
                        if context.spatial.is_none()
                            && !context.has_authored_scene()
                            && context.render_environment.is_none()
                            && context.smart_output_request_rect.is_none()
                        {
                            self.host_context = None;
                        }
                    }
                }
            });
        }
        if self.audio_effect_only {
            ui.colored_label(
                Color32::from_rgb(30, 120, 170),
                RichText::new(self.ui_kit.text("Audio-only Effect", "音声専用エフェクト")).strong(),
            );
            ui.label(self.ui_kit.text(
                "Transport: 44.1 kHz, mono, float32 little-endian raw samples",
                "転送形式: 44.1 kHz、モノラル、float32リトルエンディアンRAW",
            ));
            if ui
                .add_enabled(
                    !self.busy,
                    egui::Button::new(self.ui_kit.text(
                        "Change audio source (.f32)...",
                        "音声ソースを変更（.f32）...",
                    )),
                )
                .clicked()
            {
                self.choose_audio_input();
            }
            if let Some(path) = &self.audio_input {
                ui.monospace(path.display().to_string());
            }
            if ui
                .add_enabled(
                    !self.busy && self.audio_input.is_some(),
                    egui::Button::new(self.ui_kit.text(
                        "4. Render and save audio (.f32)...",
                        "4 音声をレンダーして保存（.f32）...",
                    )),
                )
                .clicked()
            {
                self.render_audio_and_save();
            }
        } else {
            if ui
                .add_enabled(
                    !self.busy,
                    egui::Button::new(
                        self.ui_kit
                            .text("Change image source...", "画像ソースを変更..."),
                    ),
                )
                .clicked()
            {
                self.choose_input(ctx);
            }
            if let Some(path) = &self.input_image {
                ui.monospace(path.display().to_string());
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !self.busy,
                        egui::Button::new(self.ui_kit.text(
                            "Select visual audio sidecar (.f32, optional)",
                            "音声サイドカーを選択（.f32、任意）",
                        )),
                    )
                    .clicked()
                {
                    self.choose_audio_input();
                }
                if self.audio_input.is_some()
                    && ui
                        .add_enabled(
                            !self.busy,
                            egui::Button::new(
                                self.ui_kit.text("Clear sidecar", "サイドカーを解除"),
                            ),
                        )
                        .clicked()
                {
                    self.audio_input = None;
                }
            });
            if let Some(path) = &self.audio_input {
                ui.monospace(format!("Audio sidecar: {}", path.display()));
            }
            if self.audio_input.is_some() {
                ui.label("Sidecar mode: classic ARGB8, mono float32 LE, 44.1 kHz");
            }
            if ui
                .add_enabled(
                    !self.busy,
                    egui::Button::new(self.ui_kit.text(
                        "Select AE reference output (optional)",
                        "AE参照出力を選択（任意）",
                    )),
                )
                .clicked()
            {
                self.choose_reference(ctx);
            }
            if let Some(path) = &self.reference_image {
                ui.monospace(format!("Reference: {}", path.display()));
            }
            let native_actions_ready = render_action_enabled(
                self.busy,
                self.selection.is_some(),
                self.input_image.is_some(),
                self.session_approved,
                self.selection_stale,
                self.smart_render_capability.is_some(),
            );
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        self.current_image_render_ready(),
                        egui::Button::new(
                            self.ui_kit
                                .text("Render current frame", "現在のフレームをレンダー"),
                        ),
                    )
                    .clicked()
                {
                    self.quick_render();
                }
                if ui
                    .add_enabled(
                        self.current_image_render_ready(),
                        egui::Button::new(
                            self.ui_kit
                                .text("Render and save PNG...", "レンダーしてPNG保存..."),
                        ),
                    )
                    .clicked()
                {
                    self.render_and_save();
                }
                if ui
                    .add_enabled(
                        native_actions_ready,
                        egui::Button::new(self.ui_kit.text(
                            "Run 6-case compatibility matrix",
                            "6条件の互換性マトリクスを実行",
                        )),
                    )
                    .clicked()
                {
                    self.run_compatibility_matrix();
                }
            });
        }
    }
}
