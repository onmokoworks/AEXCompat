use super::super::ui::UiLanguage;
use super::HarnessApp;
use crate::gui_state::MAX_EFFECT_CHAIN_STAGES;
use eframe::egui;

impl HarnessApp {
    fn show_header_panel(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("header").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self
                        .ui_kit
                        .segmented_toggle(
                            ui,
                            "language-toggle",
                            self.ui_kit.language_is(UiLanguage::Japanese),
                            "EN",
                            "JA",
                        )
                        .clicked()
                    {
                        let language = if self.ui_kit.language_is(UiLanguage::Japanese) {
                            UiLanguage::English
                        } else {
                            UiLanguage::Japanese
                        };
                        self.ui_kit.set_language(language);
                    }
                    if self
                        .ui_kit
                        .segmented_toggle(
                            ui,
                            "color-mode-toggle",
                            !self.ui_kit.dark_mode,
                            "Dark",
                            "Light",
                        )
                        .clicked()
                    {
                        self.ui_kit.toggle_color_mode();
                    }
                    if self.busy {
                        ui.spinner();
                    }
                    self.licenses
                        .about_button(ui, self.ui_kit.text("About", "ライセンス"));
                });
            });
            ui.separator();
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                let aex_ready = self.selection.is_some();
                let image_ready = self.input_image.is_some();
                let output_ready = self.preview.is_some();
                let aex_label = if aex_ready {
                    self.ui_kit.text("1  AEX  SELECTED", "1  AEX  選択済み")
                } else {
                    "1  AEX"
                };
                self.ui_kit.workflow_label(
                    ui,
                    aex_label,
                    if aex_ready {
                        self.ui_kit.success_foreground()
                    } else {
                        self.ui_kit.muted_foreground()
                    },
                );
                if self
                    .ui_kit
                    .compact_button(
                        ui,
                        self.ui_kit.text("Add AEX...", "AEXを追加..."),
                        self.chain_edit_ready()
                            && self.effect_chain.len() < MAX_EFFECT_CHAIN_STAGES,
                    )
                    .clicked()
                {
                    self.add_chain_effect();
                }
                if self
                    .ui_kit
                    .compact_button(
                        ui,
                        self.ui_kit.text("Close", "閉じる"),
                        aex_ready && self.chain_edit_ready(),
                    )
                    .clicked()
                {
                    self.remove_chain_effect();
                }
                ui.separator();
                let image_label = if image_ready {
                    self.ui_kit.text("2  INPUT  READY", "2  入力  準備完了")
                } else {
                    self.ui_kit.text("2  INPUT", "2  入力")
                };
                self.ui_kit.workflow_label(
                    ui,
                    image_label,
                    if image_ready {
                        self.ui_kit.success_foreground()
                    } else {
                        self.ui_kit.muted_foreground()
                    },
                );
                if self
                    .ui_kit
                    .compact_button(
                        ui,
                        self.ui_kit.text("Choose image...", "画像を選択..."),
                        !self.busy,
                    )
                    .clicked()
                {
                    self.choose_input(ctx);
                    self.viewer_mode = 0;
                }
                ui.separator();
                let output_label = if output_ready {
                    self.ui_kit.text("3  OUTPUT  READY", "3  出力  準備完了")
                } else {
                    self.ui_kit.text("3  RENDER", "3  レンダー")
                };
                self.ui_kit.workflow_label(
                    ui,
                    output_label,
                    if output_ready {
                        self.ui_kit.success_foreground()
                    } else {
                        self.ui_kit.muted_foreground()
                    },
                );
                let can_render = self.current_image_render_ready();
                if ui
                    .scope(|ui| {
                        self.ui_kit.compact_primary_button(
                            ui,
                            self.ui_kit.text("Render preview", "プレビューをレンダー"),
                            can_render,
                        )
                    })
                    .inner
                    .clicked()
                {
                    self.quick_render();
                }
                if self
                    .ui_kit
                    .compact_button(
                        ui,
                        self.ui_kit.text("Save PNG...", "PNG保存..."),
                        can_render,
                    )
                    .clicked()
                {
                    self.render_and_save();
                }
                ui.separator();
                let live_render_changed = self
                    .ui_kit
                    .checkbox(
                        ui,
                        &mut self.live_render,
                        self.ui_kit.text("Auto Update", "自動更新"),
                        true,
                    )
                    .changed();
                if live_render_changed && !self.live_render {
                    self.pending_live_render = false;
                    if self.pending_parameter_slot.is_none() {
                        self.live_render_due = None;
                    }
                }
            });
            ui.add_space(8.0);
        });
    }
}

impl eframe::App for HarnessApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.ui_kit.install(ctx);
        self.accept_dropped_input(ctx);
        self.poll(ctx);
        self.dispatch_pending_parameter_change(ctx);
        self.check_selected_identity();
        if self.inspect_after_refresh && !self.busy {
            self.inspect_after_refresh = false;
            self.inspect_parameters_async();
        }
        self.licenses.show(ctx);
        self.show_header_panel(ctx);
        let render_input_before = self.current_render_input_fingerprint();
        self.show_analysis_panel(ctx);
        if self.current_render_input_fingerprint() != render_input_before {
            self.clear_render_output();
        }
        crate::shared_ui::show_workspace_body(ctx, |region, ui| match region {
            crate::shared_ui::WorkspaceRegion::EffectControls => self.show_effect_controls(ui),
            crate::shared_ui::WorkspaceRegion::Viewer => self.show_workspace_viewer(ui),
        });
        self.show_image_viewer(ctx);
        if ctx.input(|input| !input.raw.hovered_files.is_empty()) {
            let rect = ctx.content_rect().shrink(18.0);
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Tooltip,
                egui::Id::new("input-image-drop-target"),
            ));
            painter.rect(
                rect,
                12.0,
                self.ui_kit.theme.palette.background.gamma_multiply(0.92),
                egui::Stroke::new(2.0, self.ui_kit.theme.palette.primary),
                egui::StrokeKind::Inside,
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                self.ui_kit
                    .text("Drop one input image", "入力画像を1枚ドロップ"),
                egui::FontId::proportional(22.0),
                self.ui_kit.theme.palette.foreground,
            );
        }
    }
}
