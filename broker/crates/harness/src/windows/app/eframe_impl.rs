use super::super::ui::UiLanguage;
use super::HarnessApp;
use crate::gui_state::MAX_EFFECT_CHAIN_STAGES;
use eframe::egui;

impl HarnessApp {
    fn show_header_panel(&mut self, ctx: &egui::Context) {
        let header_frame = egui::Frame::side_top_panel(&ctx.style())
            .fill(self.ui_kit.theme.palette.card)
            .inner_margin(egui::Margin::symmetric(12, 7))
            .stroke(egui::Stroke::new(1.0, self.ui_kit.theme.palette.border));
        egui::TopBottomPanel::top("header")
            .frame(header_frame)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("AEXCompat")
                            .size(14.5)
                            .strong()
                            .color(self.ui_kit.theme.palette.foreground),
                    );
                    ui.separator();

                    let aex_ready = self.selection.is_some();
                    let image_ready = self.input_image.is_some();
                    let can_render = self.current_image_render_ready();

                    self.ui_kit.status_dot(ui, aex_ready);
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
                    if aex_ready
                        && self
                            .ui_kit
                            .compact_button(
                                ui,
                                self.ui_kit.text("Close", "閉じる"),
                                self.chain_edit_ready(),
                            )
                            .clicked()
                    {
                        self.remove_chain_effect();
                    }

                    ui.separator();
                    self.ui_kit.status_dot(ui, image_ready);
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
                    }

                    ui.separator();
                    if ui
                        .scope(|ui| {
                            self.ui_kit.compact_primary_button(
                                ui,
                                self.ui_kit.text("Render", "レンダー"),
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
                    let live_render_changed = self
                        .ui_kit
                        .checkbox(
                            ui,
                            &mut self.live_render,
                            self.ui_kit.text("Auto", "自動更新"),
                            true,
                        )
                        .changed();
                    if live_render_changed && !self.live_render {
                        self.pending_live_render = false;
                        if self.pending_parameter_slot.is_none() {
                            self.live_render_due = None;
                        }
                    }
                    if self
                        .ui_kit
                        .compact_button(
                            ui,
                            self.ui_kit.text("Reset All", "全リセット"),
                            !self.busy && (aex_ready || image_ready),
                        )
                        .clicked()
                    {
                        self.reset_session_and_ui_state();
                    }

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
                        self.licenses
                            .about_button(ui, self.ui_kit.text("About", "ライセンス"));
                        if self.busy {
                            ui.spinner();
                        }
                    });
                });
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
