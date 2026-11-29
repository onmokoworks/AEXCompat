use super::super::render_contract::visible_report_summary;
use super::super::viewer::show_viewer_texture;
use super::HarnessApp;
use eframe::egui;
use eframe::egui::{Color32, RichText};

const COLUMN_HEADER_HEIGHT: f32 = 84.0;

pub(super) fn fixed_column_header(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    let (header_rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), COLUMN_HEADER_HEIGHT),
        egui::Sense::hover(),
    );
    let mut header_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(header_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    add_contents(&mut header_ui);
}

fn fit_size_to_aspect(available: egui::Vec2, aspect: f32) -> egui::Vec2 {
    let available = available.max(egui::vec2(1.0, 1.0));
    let width = available.x.min(available.y * aspect);
    egui::vec2(width, width / aspect)
}

impl HarnessApp {
    pub(super) fn show_image_viewer(&mut self, ctx: &egui::Context) {
        if !self.viewer_open {
            return;
        }
        let mut open = self.viewer_open;
        egui::Window::new("FHD Image Viewer")
            .open(&mut open)
            .default_size(egui::vec2(1600.0, 900.0))
            .min_size(egui::vec2(640.0, 360.0))
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let input_clicked = ui
                        .add_enabled_ui(self.input_preview.is_some(), |ui| {
                            self.ui_kit.tab_button(ui, "Input", self.viewer_mode == 0)
                        })
                        .inner
                        .clicked();
                    if input_clicked {
                        self.viewer_mode = 0;
                    }
                    let output_clicked = ui
                        .add_enabled_ui(self.preview.is_some(), |ui| {
                            self.ui_kit
                                .tab_button(ui, "AEX output", self.viewer_mode == 1)
                        })
                        .inner
                        .clicked();
                    if output_clicked {
                        self.viewer_mode = 1;
                    }
                    let compare_clicked = ui
                        .add_enabled_ui(
                            self.input_preview.is_some() && self.preview.is_some(),
                            |ui| self.ui_kit.tab_button(ui, "Compare", self.viewer_mode == 2),
                        )
                        .inner
                        .clicked();
                    if compare_clicked {
                        self.viewer_mode = 2;
                    }
                    ui.separator();
                    ui.label("FHD canvas / aspect-fit");
                    ui.separator();
                    ui.monospace(format!("{:.0}%", self.viewer_zoom * 100.0));
                    let active_view_available = match self.viewer_mode {
                        0 => self.input_preview.is_some(),
                        1 => self.preview.is_some(),
                        _ => self.input_preview.is_some() && self.preview.is_some(),
                    };
                    if self
                        .ui_kit
                        .compact_button(ui, "Fit", active_view_available)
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
                        "Input",
                        self.input_preview.as_ref(),
                        &mut self.viewer_zoom,
                        &mut self.viewer_pan,
                    ),
                    1 => show_viewer_texture(
                        ui,
                        "AEX output",
                        self.preview.as_ref(),
                        &mut self.viewer_zoom,
                        &mut self.viewer_pan,
                    ),
                    _ => ui.columns(2, |columns| {
                        show_viewer_texture(
                            &mut columns[0],
                            "Input",
                            self.input_preview.as_ref(),
                            &mut self.viewer_zoom,
                            &mut self.viewer_pan,
                        );
                        show_viewer_texture(
                            &mut columns[1],
                            "AEX output",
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
        fixed_column_header(ui, |ui| {
            ui.horizontal(|ui| {
                if self
                    .ui_kit
                    .tab_button(
                        ui,
                        self.ui_kit.text("VIEW", "ビュー"),
                        self.viewer_mode != 2,
                    )
                    .clicked()
                {
                    self.viewer_mode = if self.preview.is_some() { 1 } else { 0 };
                }
                let compare_clicked = ui
                    .add_enabled_ui(
                        self.input_preview.is_some() && self.preview.is_some(),
                        |ui| {
                            self.ui_kit.tab_button(
                                ui,
                                self.ui_kit.text("COMPARE", "比較"),
                                self.viewer_mode == 2,
                            )
                        },
                    )
                    .inner
                    .clicked();
                if compare_clicked {
                    self.viewer_mode = 2;
                }
            });
            ui.horizontal(|ui| {
                let label = match self.viewer_mode {
                    0 => self.input_preview.as_ref().map(|texture| texture.size()),
                    1 => self.preview.as_ref().map(|texture| texture.size()),
                    _ => None,
                };
                if let Some([width, height]) = label {
                    ui.monospace(format!("{width} x {height}"));
                } else {
                    ui.weak(
                        self.ui_kit
                            .text("FHD workspace / aspect fit", "FHD表示 / 比率を維持"),
                    );
                }
                if self.rendering {
                    ui.spinner();
                    ui.weak(self.ui_kit.text("Rendering...", "レンダー中..."));
                }
            });
        });
        ui.separator();

        let toolbar_height = 42.0;
        let viewer_available = egui::vec2(
            ui.available_width(),
            (ui.available_height() - toolbar_height).max(1.0),
        );
        let viewer_size = fit_size_to_aspect(viewer_available, 16.0 / 9.0);
        ui.horizontal(|ui| {
            ui.add_space(((ui.available_width() - viewer_size.x) * 0.5).max(0.0));
            ui.allocate_ui_with_layout(
                viewer_size,
                egui::Layout::top_down(egui::Align::Center),
                |ui| match self.viewer_mode {
                0 if self.input_preview.is_some() => show_viewer_texture(
                    ui,
                    "Input",
                    self.input_preview.as_ref(),
                    &mut self.viewer_zoom,
                    &mut self.viewer_pan,
                ),
                0 => {
                    let ui_kit = self.ui_kit.clone();
                    ui.centered_and_justified(|ui| {
                        ui_kit.onboarding_card(ui, |ui| {
                                ui.set_max_width(560.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        RichText::new(ui_kit.text(
                                            "Start a render workspace",
                                            "レンダーワークスペースを開始",
                                        ))
                                            .size(24.0)
                                            .strong(),
                                    );
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(
                                            ui_kit.text(
                                                "Choose an After Effects plug-in and an input image. AEXCompat will load the effect controls before any native render runs.",
                                                "After Effectsプラグインと入力画像を選択してください。ネイティブレンダーの前にエフェクトコントロールを読み込みます。",
                                            ),
                                        )
                                        .color(ui_kit.muted_foreground()),
                                    );
                                    ui.add_space(20.0);
                                    ui.horizontal(|ui| {
                                        if ui_kit
                                            .primary_button(
                                                ui,
                                                ui_kit.text("1  Choose AEX...", "1  AEXを選択..."),
                                                !self.busy,
                                            )
                                            .clicked()
                                        {
                                            self.reset_and_choose_aex();
                                        }
                                        if ui_kit
                                            .secondary_button(
                                                ui,
                                                ui_kit.text(
                                                    "2  Choose image...",
                                                    "2  画像を選択...",
                                                ),
                                                !self.busy,
                                            )
                                            .clicked()
                                        {
                                            self.choose_input(ui.ctx());
                                        }
                                    });
                                    ui.add_space(12.0);
                                    ui.weak(ui_kit.text(
                                        "Selecting an AEX scans its identity and dependencies, then inspects Effect Controls in an isolated worker. Rendering stays disabled until both inputs are ready.",
                                        "AEX選択後、識別情報と依存関係を確認し、隔離ワーカーでエフェクトコントロールを検査します。両方の入力が揃うまでレンダーは無効です。",
                                    ));
                                });
                            });
                    });
                }
                1 if self.preview.is_some() => show_viewer_texture(
                    ui,
                    "AEX output",
                    self.preview.as_ref(),
                    &mut self.viewer_zoom,
                    &mut self.viewer_pan,
                ),
                1 => {
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            if self.rendering {
                                ui.spinner();
                                ui.label(
                                    self.ui_kit.text(
                                        "Rendering AEX output...",
                                        "AEX出力をレンダーしています...",
                                    ),
                                );
                            } else {
                                ui.colored_label(
                                    Color32::from_rgb(225, 155, 65),
                                    RichText::new(self.ui_kit.text(
                                        "AEX output is not available",
                                        "AEX出力はまだありません",
                                    ))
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
                        "Input",
                        self.input_preview.as_ref(),
                        &mut self.viewer_zoom,
                        &mut self.viewer_pan,
                    );
                    show_viewer_texture(
                        &mut columns[1],
                        "AEX output",
                        self.preview.as_ref(),
                        &mut self.viewer_zoom,
                        &mut self.viewer_pan,
                    );
                }),
                },
            );
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.monospace(format!("{:.0}%", self.viewer_zoom * 100.0));
            if self.viewer_mode != 2 {
                let showing_before = self.viewer_mode == 0;
                let eye = self
                    .ui_kit
                    .eye_button(
                        ui,
                        !showing_before,
                        self.preview.is_some(),
                        self.ui_kit.text(
                            if showing_before {
                                "Show effect result"
                            } else {
                                "Show before effect"
                            },
                            if showing_before {
                                "エフェクト適用後を表示"
                            } else {
                                "エフェクト適用前を表示"
                            },
                        ),
                    )
                    .on_hover_text(self.ui_kit.text(
                        if showing_before {
                            "Show effect result"
                        } else {
                            "Show before effect"
                        },
                        if showing_before {
                            "エフェクト適用後を表示"
                        } else {
                            "エフェクト適用前を表示"
                        },
                    ));
                if eye.clicked() {
                    self.viewer_mode = if showing_before && self.preview.is_some() {
                        1
                    } else {
                        0
                    };
                }
            }
            let active_view_available = match self.viewer_mode {
                0 => self.input_preview.is_some(),
                1 => self.preview.is_some(),
                _ => self.input_preview.is_some() && self.preview.is_some(),
            };
            if self
                .ui_kit
                .compact_button(
                    ui,
                    self.ui_kit.text("Fit", "全体表示"),
                    active_view_available,
                )
                .clicked()
            {
                self.viewer_zoom = 1.0;
                self.viewer_pan = egui::Vec2::ZERO;
            }
            if self
                .ui_kit
                .compact_button(
                    ui,
                    self.ui_kit.text("Pop out", "別ウィンドウ"),
                    self.input_preview.is_some() || self.preview.is_some(),
                )
                .clicked()
            {
                self.viewer_open = true;
            }
        });
    }
}
