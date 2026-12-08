use super::super::render_contract::visible_report_summary;
use super::super::viewer::show_viewer_texture;
use super::HarnessApp;
use eframe::egui;
use eframe::egui::{Color32, RichText};

impl HarnessApp {
    pub(super) fn show_image_viewer(&mut self, ctx: &egui::Context) {
        if !self.viewer_open {
            return;
        }
        let mut open = self.viewer_open;
        egui::Window::new(self.ui_kit.text("Image Viewer", "画像ビューア"))
            .id(egui::Id::new("image-viewer"))
            .open(&mut open)
            .default_size(egui::vec2(1600.0, 900.0))
            .min_size(egui::vec2(640.0, 360.0))
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(mode) = self.ui_kit.segmented_modes(
                        ui,
                        "popout-viewer-mode",
                        usize::from(self.viewer_mode),
                        [
                            (
                                self.ui_kit.text("Before", "適用前"),
                                self.input_preview.is_some(),
                            ),
                            (self.ui_kit.text("After", "適用後"), self.preview.is_some()),
                            (
                                self.ui_kit.text("Split", "比較"),
                                self.input_preview.is_some() && self.preview.is_some(),
                            ),
                        ],
                    ) {
                        self.viewer_mode = mode as u8;
                    }
                    ui.add_space(6.0);
                    let active_view_available = match self.viewer_mode {
                        0 => self.input_preview.is_some(),
                        1 => self.preview.is_some(),
                        _ => self.input_preview.is_some() || self.preview.is_some(),
                    };
                    match self.ui_kit.zoom_stepper(
                        ui,
                        "popout-zoom-stepper",
                        self.viewer_zoom,
                        active_view_available,
                        self.ui_kit.text("Reset to Fit", "全体表示に戻す"),
                    ) {
                        -1 => self.viewer_zoom = (self.viewer_zoom / 1.25).clamp(0.25, 8.0),
                        1 => self.viewer_zoom = (self.viewer_zoom * 1.25).clamp(0.25, 8.0),
                        2 => {
                            self.viewer_zoom = 1.0;
                            self.viewer_pan = egui::Vec2::ZERO;
                        }
                        _ => {}
                    }
                    if self
                        .ui_kit
                        .ghost_button(ui, self.ui_kit.text("Fit", "全体"), active_view_available)
                        .clicked()
                    {
                        self.viewer_zoom = 1.0;
                        self.viewer_pan = egui::Vec2::ZERO;
                    }
                });
                ui.separator();
                match self.viewer_mode {
                    0 => show_viewer_texture(
                        ui,
                        self.ui_kit.text("Before", "適用前"),
                        self.input_preview.as_ref(),
                        &mut self.viewer_zoom,
                        &mut self.viewer_pan,
                    ),
                    1 if self.preview.is_some() => show_viewer_texture(
                        ui,
                        self.ui_kit.text("After", "適用後"),
                        self.preview.as_ref(),
                        &mut self.viewer_zoom,
                        &mut self.viewer_pan,
                    ),
                    1 => {
                        ui.centered_and_justified(|ui| {
                            if self.rendering {
                                ui.spinner();
                            } else {
                                ui.label(self.ui_kit.text("No output", "出力なし"));
                            }
                        });
                    }
                    _ => ui.columns(2, |columns| {
                        show_viewer_texture(
                            &mut columns[0],
                            self.ui_kit.text("Before", "適用前"),
                            self.input_preview.as_ref(),
                            &mut self.viewer_zoom,
                            &mut self.viewer_pan,
                        );
                        show_viewer_texture(
                            &mut columns[1],
                            self.ui_kit.text("After", "適用後"),
                            self.preview.as_ref(),
                            &mut self.viewer_zoom,
                            &mut self.viewer_pan,
                        );
                    }),
                }
            });
        self.viewer_open = open;
    }

    pub(super) fn show_workspace_viewer(&mut self, ui: &mut egui::Ui) {
        let bottom_bar_height = 40.0 + ui.spacing().item_spacing.y;
        let canvas_size = egui::vec2(
            ui.available_width().max(1.0),
            (ui.available_height() - bottom_bar_height).max(1.0),
        );
        ui.allocate_ui_with_layout(
            canvas_size,
            egui::Layout::top_down(egui::Align::Center),
            |ui| match self.viewer_mode {
                0 if self.input_preview.is_some() => show_viewer_texture(
                    ui,
                    "",
                    self.input_preview.as_ref(),
                    &mut self.viewer_zoom,
                    &mut self.viewer_pan,
                ),
                0 => {
                    let ui_kit = self.ui_kit.clone();
                    let open_aex_label = ui_kit.text("Open AEX...", "AEX を開く...");
                    let open_img_label = ui_kit.text("Open image...", "画像を開く...");
                    let buttons_width = ui_kit.measure_md_button_width(ui, open_aex_label)
                        + ui_kit.measure_md_button_width(ui, open_img_label)
                        + ui.spacing().item_spacing.x;
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space((canvas_size.y * 0.36).max(24.0));
                            ui.label(
                                RichText::new(ui_kit.text(
                                    "Drop image or open AEX",
                                    "画像をドロップ、または AEX を開く",
                                ))
                                .size(15.0)
                                .color(ui_kit.muted_foreground()),
                            );
                            ui.add_space(14.0);
                            ui.horizontal(|ui| {
                                ui.add_space(
                                    ((ui.available_width() - buttons_width) * 0.5).max(0.0),
                                );
                                if ui_kit
                                    .primary_button(ui, open_aex_label, !self.busy)
                                    .clicked()
                                {
                                    self.reset_and_choose_aex();
                                }
                                if ui_kit
                                    .secondary_button(ui, open_img_label, !self.busy)
                                    .clicked()
                                {
                                    self.choose_input(ui.ctx());
                                }
                            });
                        });
                    });
                }
                1 if self.preview.is_some() => show_viewer_texture(
                    ui,
                    "",
                    self.preview.as_ref(),
                    &mut self.viewer_zoom,
                    &mut self.viewer_pan,
                ),
                1 => {
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space((canvas_size.y * 0.38).max(24.0));
                            if self.rendering {
                                ui.spinner();
                            } else {
                                ui.colored_label(
                                    Color32::from_rgb(225, 155, 65),
                                    RichText::new(self.ui_kit.text("No output", "出力なし"))
                                        .strong(),
                                );
                                ui.label(self.ui_kit.status_text(&self.status));
                                if let Some(summary) = visible_report_summary(&self.report) {
                                    ui.monospace(summary);
                                }
                            }
                        });
                    });
                }
                _ => ui.columns(2, |columns| {
                    show_viewer_texture(
                        &mut columns[0],
                        self.ui_kit.text("Before", "適用前"),
                        self.input_preview.as_ref(),
                        &mut self.viewer_zoom,
                        &mut self.viewer_pan,
                    );
                    show_viewer_texture(
                        &mut columns[1],
                        self.ui_kit.text("After", "適用後"),
                        self.preview.as_ref(),
                        &mut self.viewer_zoom,
                        &mut self.viewer_pan,
                    );
                }),
            },
        );
        let footer_frame = egui::Frame::NONE
            .fill(self.ui_kit.theme.palette.card)
            .inner_margin(egui::Margin::symmetric(12, 6));
        let footer_response = footer_frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let active_view_available = match self.viewer_mode {
                    0 => self.input_preview.is_some(),
                    1 => self.preview.is_some(),
                    _ => self.input_preview.is_some() || self.preview.is_some(),
                };
                if let Some(mode) = self.ui_kit.segmented_modes(
                    ui,
                    "workspace-viewer-mode",
                    usize::from(self.viewer_mode),
                    [
                        (
                            self.ui_kit.text("Before", "適用前"),
                            self.input_preview.is_some(),
                        ),
                        (self.ui_kit.text("After", "適用後"), self.preview.is_some()),
                        (
                            self.ui_kit.text("Split", "比較"),
                            self.input_preview.is_some() && self.preview.is_some(),
                        ),
                    ],
                ) {
                    self.viewer_mode = mode as u8;
                }
                ui.add_space(6.0);
                match self.ui_kit.zoom_stepper(
                    ui,
                    "workspace-zoom-stepper",
                    self.viewer_zoom,
                    active_view_available,
                    self.ui_kit.text("Reset to Fit", "全体表示に戻す"),
                ) {
                    -1 => self.viewer_zoom = (self.viewer_zoom / 1.25).clamp(0.25, 8.0),
                    1 => self.viewer_zoom = (self.viewer_zoom * 1.25).clamp(0.25, 8.0),
                    2 => {
                        self.viewer_zoom = 1.0;
                        self.viewer_pan = egui::Vec2::ZERO;
                    }
                    _ => {}
                }
                if self
                    .ui_kit
                    .ghost_button(ui, self.ui_kit.text("Fit", "全体"), active_view_available)
                    .clicked()
                {
                    self.viewer_zoom = 1.0;
                    self.viewer_pan = egui::Vec2::ZERO;
                }
                #[cfg(windows)]
                {
                    ui.add_space(6.0);
                    if let Some(resolution) = self.ui_kit.segmented_modes(
                        ui,
                        "workspace-preview-resolution",
                        usize::from(self.preview_resolution),
                        [
                            (self.ui_kit.text("Full", "フル"), true),
                            ("1/2", true),
                            ("1/4", true),
                        ],
                    ) {
                        let next = resolution as u8;
                        if next != self.preview_resolution {
                            self.preview_resolution = next;
                            if self.live_render
                                && (self.current_image_render_ready() || self.rendering)
                            {
                                self.pending_live_render = true;
                                self.live_render_due = Some(std::time::Instant::now());
                            }
                        }
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self
                        .ui_kit
                        .ghost_button(
                            ui,
                            self.ui_kit.text("Pop out", "別窓"),
                            self.input_preview.is_some() || self.preview.is_some(),
                        )
                        .clicked()
                    {
                        self.viewer_open = true;
                    }
                    let dims = match self.viewer_mode {
                        0 => self.input_preview.as_ref().map(|texture| texture.size()),
                        1 => self.preview.as_ref().map(|texture| texture.size()),
                        _ => None,
                    };
                    if let Some([width, height]) = dims {
                        ui.label(
                            RichText::new(format!("{width} × {height}"))
                                .monospace()
                                .size(11.5)
                                .color(self.ui_kit.muted_foreground()),
                        );
                    }
                    ui.allocate_ui_with_layout(
                        egui::vec2(18.0, 18.0),
                        egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                        |ui| {
                            if self.rendering {
                                ui.spinner();
                            }
                        },
                    );
                });
            });
        });
        // Crisp 1px top divider separating canvas from viewer footer bar.
        let top = footer_response.response.rect.top();
        ui.painter().line_segment(
            [
                egui::pos2(footer_response.response.rect.left(), top),
                egui::pos2(footer_response.response.rect.right(), top),
            ],
            egui::Stroke::new(1.0, self.ui_kit.theme.palette.border),
        );
    }
}
