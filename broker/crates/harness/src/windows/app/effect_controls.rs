use super::super::render_contract::{TaskKind, parameter_inspection_message};
use super::super::ui::UiLanguage;
use super::HarnessApp;
use super::viewer_panels::fixed_column_header;
use crate::gui_state::reset_parameter;
use eframe::egui;
use eframe::egui::RichText;
use std::time::Instant;

impl HarnessApp {
    pub(super) fn show_effect_controls(&mut self, ui: &mut egui::Ui) {
        fixed_column_header(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(
                    RichText::new(
                        self.ui_kit
                            .text("Effect Controls", "エフェクトコントロール"),
                    )
                    .size(20.0),
                );
                if self.busy && self.task_kind == TaskKind::InspectParameters {
                    ui.spinner();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self
                        .ui_kit
                        .compact_button(
                            ui,
                            self.ui_kit.text("Reset", "リセット"),
                            !self.busy && !self.parameter_defaults.is_empty(),
                        )
                        .clicked()
                    {
                        self.reset_all_parameters(Instant::now());
                    }
                });
            });
            if let Some(selection) = &self.selection {
                ui.label(
                    selection
                        .path
                        .file_stem()
                        .and_then(|name| name.to_str())
                        .unwrap_or("Selected AEX"),
                );
            } else {
                ui.label(self.ui_kit.text(
                    "Select an AEX to load its parameters.",
                    "AEXを選択するとパラメーターを読み込みます。",
                ));
            }
        });
        ui.separator();
        if let Some(notice) = self.mac_dependency_notice() {
            let message = if self.ui_kit.language == UiLanguage::Japanese {
                &notice.japanese
            } else {
                &notice.english
            };
            ui.colored_label(egui::Color32::from_rgb(220, 120, 50), message);
            ui.separator();
        }
        self.show_effect_chain(ui);
        if self.busy && self.task_kind == TaskKind::InspectParameters {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    self.ui_kit
                        .text("Loading parameters...", "パラメーターを読み込んでいます..."),
                );
            });
        } else if let Some((english, japanese)) =
            parameter_inspection_message(self.parameter_inspection_state)
        {
            ui.label(self.ui_kit.text(english, japanese));
            if ui
                .small_button(self.ui_kit.text("Reload controls", "再読込"))
                .clicked()
            {
                self.inspect_parameters_async();
            }
        }

        let japanese = self.ui_kit.language == UiLanguage::Japanese;
        let text = crate::shared_ui::EffectControlsText {
            reset: self.ui_kit.text("Reset", "リセット"),
            enabled: self.ui_kit.text("Enabled", "有効"),
            choose_image: self.ui_kit.text("Choose image", "画像を選択"),
            not_connected: self.ui_kit.text("Not connected", "未接続"),
            read_only: self.ui_kit.text("read-only", "読み取り専用"),
            layer_unavailable: if japanese {
                "このバックエンドではレイヤー画像を選択できません。"
            } else {
                "Layer selection is unavailable in this backend."
            },
            button_unavailable: if japanese {
                "このバックエンドではボタンを実行できません。"
            } else {
                "Button dispatch is unavailable in this backend."
            },
        };
        let output = crate::shared_ui::show_effect_controls(
            ui,
            &mut self.parameters,
            &self.parameter_defaults,
            &mut self.collapsed_groups,
            self.busy,
            crate::shared_ui::EffectControlCapabilities {
                choose_layer: true,
                trigger_button: true,
            },
            text,
        );
        let mut controls_changed = false;
        for intent in output.intents {
            match intent {
                crate::shared_ui::EffectControlIntent::Changed { slot, supervised } => {
                    controls_changed = true;
                    self.queue_parameter_transition(slot, supervised, Instant::now());
                }
                crate::shared_ui::EffectControlIntent::Reset { slot, supervised } => {
                    if let (Some(parameter), Some(default)) = (
                        self.parameters.iter_mut().find(|value| value.slot == slot),
                        self.parameter_defaults
                            .iter()
                            .find(|value| value.slot == slot),
                    ) {
                        if reset_parameter(parameter, default) {
                            controls_changed = true;
                            self.queue_parameter_transition(slot, supervised, Instant::now());
                        }
                    }
                }
                crate::shared_ui::EffectControlIntent::TriggerButton { slot } => {
                    controls_changed = true;
                    self.pending_parameter_slot = Some(slot);
                    self.pending_live_render = self.live_render;
                    self.live_render_due =
                        Some(Instant::now() + std::time::Duration::from_millis(500));
                }
                crate::shared_ui::EffectControlIntent::ChooseLayer { slot } => {
                    if let Some(parameter) =
                        self.parameters.iter_mut().find(|value| value.slot == slot)
                    {
                        let selected = rfd::FileDialog::new()
                            .add_filter(
                                "Image",
                                &["png", "jpg", "jpeg", "bmp", "tif", "tiff", "webp"],
                            )
                            .pick_file();
                        if selected != parameter.layer_path {
                            parameter.layer_path = selected;
                            controls_changed = true;
                        }
                    }
                }
            }
        }
        if controls_changed {
            self.clear_render_output();
        }
    }
}
