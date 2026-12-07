use super::super::preflight::{aggregate_missing_suites, load_diagnostic_history};
use super::super::viewer::show_preview;
use super::{HarnessApp, show_aegp_roundtrip_actions};
use eframe::egui;
use eframe::egui::{Color32, RichText};

pub(super) fn analysis_action_button(
    ui: &mut egui::Ui,
    enabled: bool,
    label: &str,
    help: &str,
) -> egui::Response {
    ui.add_enabled(enabled, egui::Button::new(label))
        .on_hover_text(help)
}

pub(super) fn analysis_setting_row(
    ui: &mut egui::Ui,
    label: &str,
    add_controls: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.add_sized(
            egui::vec2(112.0, ui.spacing().interact_size.y),
            egui::Label::new(label),
        );
        ui.add_space(8.0);
        add_controls(ui);
    });
}

impl HarnessApp {
    pub(super) fn show_analysis_panel(&mut self, ctx: &egui::Context) {
        let mut analysis = crate::gui_state::AnalysisPaneState {
            open: self.show_analysis_panel,
            width: self.analysis_panel_width,
        };
        crate::shared_ui::show_analysis_panel(
            ctx,
            &mut analysis,
            self.ui_kit.text("Analysis & Logs", "解析・ログ"),
            self.ui_kit.text(
                "Diagnostics, render settings and command output",
                "診断、レンダー設定、コマンド出力",
            ),
            |ui| {
                self.show_analysis_project_section(ctx, ui);
                self.show_analysis_output_section(ui);
            },
        );
        self.show_analysis_panel = analysis.open;
        self.analysis_panel_width = analysis.width;
    }

    fn show_analysis_project_section(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        crate::shared_ui::analysis_section_heading(
            ui,
            self.ui_kit.text(
                crate::shared_ui::AnalysisSection::ProjectSession.title(),
                "プロジェクト／セッション設定",
            ),
            self.ui_kit.muted_foreground(),
        );
        if analysis_action_button(
            ui,
            !self.busy,
            self.ui_kit.text("Change AEX source...", "AEXを変更..."),
            self.ui_kit.text(
                "Close the current plug-in session and choose another AEX.",
                "現在のプラグインセッションを閉じ、別のAEXを選択します。",
            ),
        )
        .clicked()
        {
            self.reset_and_choose_aex();
        }
        if let Some(selected) = &self.selection {
            let selected_path = selected.path.display().to_string();
            let selected_size = selected.size;
            let selected_hash = selected.sha256.clone();
            ui.group(|ui| {
                    ui.label(RichText::new(selected_path).strong());
                    ui.collapsing(self.ui_kit.text("Binary details and dependency DLLs", "バイナリ詳細と依存DLL"), |ui| {
                    ui.label(format!("{} bytes", selected_size));
                    ui.monospace(&selected_hash);
                    if self.selection_stale {
                        ui.colored_label(Color32::from_rgb(210, 75, 55), "Build changed: native execution is paused until reload");
                    }
                    ui.separator();
                    ui.label(RichText::new(self.ui_kit.text("Local diagnostics", "ローカル診断")).strong());
                    ui.label(format!("Events for selected SHA: {}", self.diagnostic_history.count));
                    ui.label(format!("Latest: {}", self.diagnostic_history.latest.as_deref().unwrap_or("none")));
                    if let Some(warning) = &self.diagnostic_warning {
                        ui.colored_label(Color32::from_rgb(210, 145, 40), warning);
                    }
                    if analysis_action_button(
                        ui,
                        true,
                        self.ui_kit.text("Reload diagnostics", "診断を再読込"),
                        self.ui_kit.text(
                            "Reload saved diagnostics for the selected AEX identity.",
                            "選択中AEXの識別情報に紐づく保存済み診断を再読込します。",
                        ),
                    ).clicked() {
                        self.diagnostic_history = load_diagnostic_history(&self.repository, &selected_hash);
                        self.missing_suite_aggregate = aggregate_missing_suites(&self.repository);
                    }
                    let aggregate = &self.missing_suite_aggregate;
                    ui.label(RichText::new("Missing Suite gaps across all SHA directories").strong());
                    ui.label(format!(
                        "Coverage: {}/{} SHA directories; {} validated failure events",
                        aggregate.scanned_sha_count,
                        aggregate.discovered_sha_count,
                        aggregate.valid_failure_event_count
                    ));
                    ui.label(format!(
                        "Skipped entries/files: {}; truncated: {}",
                        aggregate.skipped_count,
                        if aggregate.truncated { "yes" } else { "no" }
                    ));
                    for gap in &aggregate.top {
                        ui.monospace(format!(
                            "{}@{}  SHA gaps={}  events={}",
                            gap.name, gap.version, gap.sha_count, gap.event_count
                        ));
                    }
                    ui.separator();
                    ui.label(RichText::new(self.ui_kit.text("Session dependency DLLs", "セッション依存DLL")).strong());
                    if let Some(notice) = self.mac_dependency_notice() {
                        let message = if self.ui_kit.language_is(super::super::ui::UiLanguage::Japanese) {
                            &notice.japanese
                        } else {
                            &notice.english
                        };
                        ui.colored_label(Color32::from_rgb(220, 120, 50), message);
                    }
                    if self.dependencies.is_empty() {
                        ui.label(self.ui_kit.text("No additional DLLs selected.", "追加DLLは選択されていません。"));
                    }
                    for warning in &self.preflight_warnings {
                        ui.colored_label(
                            Color32::from_rgb(210, 145, 40),
                            format!(
                                "Preflight note: {} ({}) was not found beside the AEX; it may be supplied by the runtime environment.",
                                warning.basename,
                                warning.kind.as_str()
                            ),
                        );
                    }
                    let mut remove = None;
                    for (index, dependency) in self.dependencies.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let basename = dependency.path.file_name().and_then(|name| name.to_str()).unwrap_or("<invalid>");
                            let short_hash = dependency.sha256.get(..12).unwrap_or(&dependency.sha256);
                            ui.monospace(format!("{basename}  {short_hash}...  {} bytes", dependency.size));
                            if ui.add_enabled(!self.busy, egui::Button::new(self.ui_kit.text("Remove", "削除"))).clicked() {
                                remove = Some(index);
                            }
                        });
                    }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!self.busy, egui::Button::new(self.ui_kit.text("Add DLL", "DLLを追加"))).clicked() {
                            self.add_dependency();
                        }
                        if ui.add_enabled(!self.busy && !self.dependencies.is_empty(), egui::Button::new(self.ui_kit.text("Clear all", "すべて消去"))).clicked() {
                            self.dependencies.clear();
                            self.preflight_warnings.clear();
                            self.approved_dependencies.clear();
                            self.session_approved = true;
                            self.status = "Dependency list cleared.".into();
                            self.close_live_session();
                        }
                    });
                    if let Some(index) = remove {
                        self.dependencies.remove(index);
                        if self.dependencies.is_empty() {
                            self.approved_dependencies.clear();
                            self.session_approved = true;
                            self.close_live_session();
                        } else if let Err(error) = self.approve_session() {
                            self.invalidate_session_approval("Dependency manifest validation failed.");
                            self.report = error;
                        }
                    }
                    ui.label("The selected binary is hashed automatically and runs in a crash-contained worker. This is not a security sandbox.");
                    if analysis_action_button(ui, !self.busy, self.ui_kit.text("Reload rebuilt AEX", "再ビルドしたAEXを再読込"), self.ui_kit.text("Re-hash the selected file and rebuild its approved session.", "選択中ファイルを再ハッシュし、承認済みセッションを作り直します。")).clicked() {
                        self.refresh_aex();
                    }
                    });
                });
            if self.session_approved && !self.selection_stale {
                ui.add_space(10.0);
                if analysis_action_button(
                    ui,
                    !self.busy,
                    self.ui_kit
                        .text("Reload Effect Controls", "エフェクトコントロールを再読込"),
                    self.ui_kit.text(
                        "Inspect the selected AEX controls again in an isolated worker.",
                        "隔離ワーカーで選択中AEXのコントロールを再検査します。",
                    ),
                )
                .clicked()
                {
                    self.inspect_parameters_async();
                }

                self.show_analysis_advanced_section(ui);
                self.show_analysis_render_settings_section(ctx, ui);
            }
        }
    }

    fn show_analysis_advanced_section(&mut self, ui: &mut egui::Ui) {
        crate::shared_ui::analysis_section_heading(
            ui,
            self.ui_kit.text(
                crate::shared_ui::AnalysisSection::Advanced.title(),
                "高度な機能",
            ),
            self.ui_kit.muted_foreground(),
        );
        ui.collapsing(self.ui_kit.text("Developer probes and diagnostics", "開発者向けプローブと診断"), |ui| {
                    ui.label(RichText::new(self.ui_kit.text("DEPENDENCIES", "依存関係")).small().strong());
                    ui.horizontal(|ui| {
                        if analysis_action_button(ui, !self.busy, self.ui_kit.text("Inspect all", "すべて検査"), self.ui_kit.text("Inspect every imported dependency in isolation.", "読み込まれるすべての依存DLLを隔離検査します。")).clicked() { self.inspect_external_dependencies(false); }
                        if analysis_action_button(ui, !self.busy, self.ui_kit.text("Inspect missing", "不足分を検査"), self.ui_kit.text("Inspect only dependencies that are currently unresolved.", "現在不足している依存DLLだけを検査します。")).clicked() { self.inspect_external_dependencies(true); }
                    });
                    ui.add_space(8.0);
                    ui.label(RichText::new(self.ui_kit.text("SEQUENCE STATE", "シーケンス状態")).small().strong());
                    if analysis_action_button(ui, !self.busy, self.ui_kit.text("Two-frame persistence", "2フレーム永続性"), self.ui_kit.text("Check whether sequence state survives across two frames.", "シーケンス状態が2フレーム間で維持されるか検査します。")).clicked() { self.probe_persistent_sequence(); }
                    if analysis_action_button(ui, !self.busy, self.ui_kit.text("Save / reload", "保存／再読込"), self.ui_kit.text("Round-trip flattened sequence data through save and reload.", "シーケンスデータを保存・再読込して復元性を検査します。")).clicked() { self.probe_flattened_sequence(); }
                    if analysis_action_button(ui, !self.busy, self.ui_kit.text("Non-destructive save", "非破壊保存"), self.ui_kit.text("Verify that saving a copy does not mutate the live sequence.", "コピー保存が実行中のシーケンスを変更しないか検査します。")).clicked() { self.probe_copied_flattened_sequence(); }
                    ui.add_space(8.0);
                    ui.label(RichText::new(self.ui_kit.text("RENDER CONTRACT", "レンダー契約")).small().strong());
                    if analysis_action_button(ui, !self.busy, self.ui_kit.text("Options dialog", "オプション画面"), self.ui_kit.text("Open the effect options dialog in the isolated worker.", "隔離ワーカーでエフェクトのオプション画面を検査します。")).clicked() { self.probe_options_dialog(); }
                    if analysis_action_button(ui, !self.busy, self.ui_kit.text("Automatic options", "自動オプション"), self.ui_kit.text("Exercise the automatic options-dialog selector path.", "自動オプションダイアログのセレクター経路を検査します。")).clicked() { self.probe_automatic_options_dialog(); }
                    if analysis_action_button(ui, !self.busy, self.ui_kit.text("Classic NOP_RENDER", "Classic NOP_RENDER"), self.ui_kit.text("Verify classic NOP_RENDER input passthrough.", "Classic経路のNOP_RENDER入力パススルーを検査します。")).clicked() { self.probe_nop_render(); }
                    if analysis_action_button(ui, !self.busy, self.ui_kit.text("SmartFX NOP_RENDER", "SmartFX NOP_RENDER"), self.ui_kit.text("Verify SmartFX NOP_RENDER input passthrough.", "SmartFX経路のNOP_RENDER入力パススルーを検査します。")).clicked() { self.probe_smart_nop_render(); }
                    if analysis_action_button(ui, !self.busy, self.ui_kit.text("Classic input write", "Classic入力書込"), self.ui_kit.text("Detect writes to the protected classic input buffer.", "保護されたClassic入力バッファーへの書込みを検査します。")).clicked() { self.probe_input_buffer_write(); }
                    if analysis_action_button(ui, !self.busy, self.ui_kit.text("SmartFX input write", "SmartFX入力書込"), self.ui_kit.text("Detect writes to the protected SmartFX input buffer.", "保護されたSmartFX入力バッファーへの書込みを検査します。")).clicked() { self.probe_smart_input_buffer_write(); }
                    if analysis_action_button(ui, !self.busy, self.ui_kit.text("FRAME_SETUP expand", "FRAME_SETUP拡張"), self.ui_kit.text("Probe an effect that requests a larger output frame.", "出力フレームの拡張要求を検査します。")).clicked() { self.probe_frame_resize(true); }
                    if analysis_action_button(ui, !self.busy, self.ui_kit.text("FRAME_SETUP shrink", "FRAME_SETUP縮小"), self.ui_kit.text("Probe an effect that requests a smaller output frame.", "出力フレームの縮小要求を検査します。")).clicked() { self.probe_frame_resize(false); }
                    ui.add_space(8.0);
                    ui.label(RichText::new(self.ui_kit.text("CUSTOM UI EVENTS", "カスタムUIイベント")).small().strong());
                    if self.parameters.iter().any(|parameter| parameter.custom_ui_events & 4 != 0)
                        && analysis_action_button(ui, !self.busy, self.ui_kit.text("Cursor query", "カーソル照会"), self.ui_kit.text("Ask the effect which cursor should be shown at the test point.", "指定位置で表示するカーソルをエフェクトへ照会します。")).clicked()
                    {
                        self.probe_custom_ui_cursor();
                    }
                    if self.parameters.iter().any(|parameter| parameter.custom_ui_events != 0)
                        && analysis_action_button(ui, !self.busy, self.ui_kit.text("Record draw", "描画を記録"), self.ui_kit.text("Capture the effect's custom-control draw commands.", "カスタムコントロールの描画命令を記録します。")).clicked()
                    {
                        self.probe_custom_ui_draw();
                    }
                    if self.parameters.iter().any(|parameter| parameter.custom_ui_events != 0) {
                        let changed = ui.checkbox(
                            &mut self.apply_custom_ui_draw_to_render,
                            self.ui_kit.text("Draw custom UI before each render", "各レンダー前にカスタムUIを描画"),
                        ).changed();
                        if changed && self.apply_custom_ui_draw_to_render {
                            self.apply_custom_ui_click_to_render = false;
                        }
                    }
                    if self.parameters.iter().any(|parameter| parameter.custom_ui_events != 0)
                        && analysis_action_button(ui, !self.busy, self.ui_kit.text("Lifecycle", "ライフサイクル"), self.ui_kit.text("Run the custom UI open, draw, and close lifecycle.", "カスタムUIの開始・描画・終了を順に検査します。")).clicked()
                    {
                        self.probe_custom_ui_lifecycle();
                    }
                    if self.parameters.iter().any(|parameter| parameter.custom_ui_events != 0)
                        && analysis_action_button(ui, !self.busy, self.ui_kit.text("Dispatch idle", "アイドル送信"), self.ui_kit.text("Send one idle event to the custom UI.", "カスタムUIへアイドルイベントを1回送信します。")).clicked()
                    {
                        self.probe_custom_ui_idle();
                    }
                    if self.parameters.iter().any(|parameter| parameter.custom_ui_events != 0) {
                        ui.group(|ui| {
                            ui.label(RichText::new(self.ui_kit.text("Custom UI key event", "カスタムUIキーイベント")).strong());
                            ui.horizontal(|ui| {
                                ui.label(self.ui_kit.text("Keycode", "キーコード"));
                                ui.add(egui::DragValue::new(&mut self.custom_ui_keycode).range(0u32..=0xC000_FFFFu32));
                                ui.label(format!("0x{:08X}", self.custom_ui_keycode));
                                ui.label(self.ui_kit.text("Modifiers", "修飾キー"));
                                ui.add(egui::DragValue::new(&mut self.custom_ui_key_modifiers));
                                if analysis_action_button(ui, !self.busy, self.ui_kit.text("Dispatch key", "キーを送信"), self.ui_kit.text("Send this key event to the custom control.", "このキーイベントをカスタムコントロールへ送信します。")).clicked() {
                                    self.probe_custom_ui_keydown();
                                }
                            });
                            ui.label(self.ui_kit.text("Default is printable A. The custom UI click X/Y values are used as the screen point.", "初期値は入力可能なAです。カスタムUIクリックのX/Yを画面座標として使います。"));
                        });
                    }
                    if self.parameters.iter().any(|parameter| parameter.custom_ui_events & 4 != 0) {
                        ui.group(|ui| {
                            ui.label(RichText::new(self.ui_kit.text("Custom UI click", "カスタムUIクリック")).strong());
                            ui.horizontal(|ui| {
                                ui.label("X");
                                ui.add(egui::DragValue::new(&mut self.custom_ui_click_point[0]).range(0..=8192));
                                ui.label("Y");
                                ui.add(egui::DragValue::new(&mut self.custom_ui_click_point[1]).range(0..=8192));
                                ui.color_edit_button_rgba_unmultiplied(&mut self.custom_ui_click_color);
                                if analysis_action_button(ui, !self.busy, self.ui_kit.text("Dispatch click", "クリックを送信"), self.ui_kit.text("Send a click with the selected point and color.", "指定した位置と色でクリックを送信します。")).clicked() {
                                    self.probe_custom_ui_click();
                                }
                            });
                            let changed = ui.checkbox(
                                &mut self.apply_custom_ui_click_to_render,
                                self.ui_kit.text("Apply this click before each render", "各レンダー前にこのクリックを適用"),
                            ).changed();
                            if changed && self.apply_custom_ui_click_to_render {
                                self.apply_custom_ui_draw_to_render = false;
                            }
                        });
                    }
                    if self.parameters.iter().any(|parameter| parameter.custom_ui_events & 3 != 0) {
                        ui.group(|ui| {
                            ui.label(RichText::new(self.ui_kit.text("Comp / Layer custom UI drag", "コンポ／レイヤーのカスタムUIドラッグ")).strong());
                            ui.horizontal(|ui| {
                                ui.label(self.ui_kit.text("End X", "終了X"));
                                ui.add(egui::DragValue::new(&mut self.custom_ui_drag_end[0]).range(0..=8192));
                                ui.label(self.ui_kit.text("End Y", "終了Y"));
                                ui.add(egui::DragValue::new(&mut self.custom_ui_drag_end[1]).range(0..=8192));
                                ui.label(self.ui_kit.text("Steps", "ステップ数"));
                                ui.add(egui::DragValue::new(&mut self.custom_ui_drag_steps).range(1..=32));
                                if analysis_action_button(ui, !self.busy, self.ui_kit.text("Dispatch drag", "ドラッグを送信"), self.ui_kit.text("Send the configured multi-step drag gesture.", "設定した複数ステップのドラッグ操作を送信します。")).clicked() {
                                    self.probe_custom_ui_drag();
                                }
                            });
                            ui.label(self.ui_kit.text("The custom UI click X/Y values above are used as the drag start.", "上のクリックX/Yをドラッグ開始位置として使います。"));
                            if analysis_action_button(ui, !self.busy, self.ui_kit.text("Mouse exited", "マウス退出"), self.ui_kit.text("Notify the custom control that the pointer left its bounds.", "ポインターが領域外へ出たことを通知します。")).clicked() {
                                self.probe_custom_ui_mouse_exited();
                            }
                        });
                    }
                    ui.collapsing(self.ui_kit.text("AEGP diagnostics (advanced)", "AEGP診断（高度）"), |ui| {
                        if analysis_action_button(ui, !self.busy, self.ui_kit.text("Initialize", "初期化"), self.ui_kit.text("Initialize the selected binary through the AEGP entry path.", "選択中のバイナリをAEGP経路で初期化します。")).clicked() { self.initialize_aegp(); }
                        if analysis_action_button(ui, !self.busy, self.ui_kit.text("Update menu", "メニュー更新"), self.ui_kit.text("Dispatch one AEGP update-menu callback.", "AEGPメニュー更新コールバックを1回送信します。")).clicked() { self.update_aegp_menu(); }
                        if analysis_action_button(ui, !self.busy, self.ui_kit.text("Idle tick", "アイドル1回"), self.ui_kit.text("Dispatch one AEGP idle callback.", "AEGPアイドルコールバックを1回送信します。")).clicked() { self.dispatch_aegp_idle(); }
                        if analysis_action_button(ui, !self.busy, self.ui_kit.text("Command ON / OFF", "コマンドON／OFF"), self.ui_kit.text("Run an AEGP command enable/disable round trip.", "AEGPコマンドの有効・無効往復を検査します。")).clicked() { self.dispatch_aegp_command_roundtrip(); }
                        if analysis_action_button(ui, !self.busy, self.ui_kit.text("Active idle", "アクティブアイドル"), self.ui_kit.text("Run the active-item idle callback round trip.", "アクティブ項目のアイドル往復を検査します。")).clicked() { self.dispatch_aegp_active_idle_roundtrip(); }
                        if analysis_action_button(ui, !self.busy, self.ui_kit.text("Comp idle", "コンポアイドル"), self.ui_kit.text("Run the composition idle callback round trip.", "コンポジションのアイドル往復を検査します。")).clicked() { self.dispatch_aegp_comp_idle_roundtrip(); }
                        let (clicked, _) = show_aegp_roundtrip_actions(ui, self.busy, &self.ui_kit);
                        if let Some(action) = clicked {
                            self.dispatch_aegp_roundtrip(action);
                        }
                    });
                    });
    }

    fn show_analysis_output_section(&mut self, ui: &mut egui::Ui) {
        crate::shared_ui::analysis_section_heading(
            ui,
            self.ui_kit.text(
                crate::shared_ui::AnalysisSection::Output.title(),
                "解析／ログ出力",
            ),
            self.ui_kit.muted_foreground(),
        );
        ui.label(RichText::new(self.ui_kit.status_text(&self.status)).strong());
        if let Some(path) = &self.output_image {
            ui.monospace(format!("Output: {}", path.display()));
        }
        if self.input_preview.is_some()
            || self.preview.is_some()
            || self.reference_preview.is_some()
        {
            if ui
                .button(
                    self.ui_kit
                        .text("Open FHD image viewer", "FHD画像ビューアーを開く"),
                )
                .clicked()
            {
                self.viewer_open = true;
                self.viewer_mode = if self.preview.is_some() { 2 } else { 0 };
            }
            ui.columns(3, |columns| {
                show_preview(&mut columns[0], "Input", self.input_preview.as_ref());
                show_preview(&mut columns[1], "AEX output", self.preview.as_ref());
                show_preview(
                    &mut columns[2],
                    "AE reference",
                    self.reference_preview.as_ref(),
                );
            });
        }
        if let Some(comparison) = &self.pixel_comparison {
            ui.group(|ui| match comparison {
                Ok(comparison) => {
                    let color = if comparison.exact() {
                        Color32::from_rgb(30, 150, 95)
                    } else {
                        Color32::from_rgb(215, 145, 40)
                    };
                    ui.colored_label(
                        color,
                        RichText::new(if comparison.exact() {
                            "Pixel-exact match with AE reference"
                        } else {
                            "Pixel difference from AE reference"
                        })
                        .strong(),
                    );
                    ui.monospace(format!(
                        "{}x{} | differing pixels: {} / {} | max channel error: {} | MAE: {:.6}",
                        comparison.width,
                        comparison.height,
                        comparison.differing_pixels,
                        u64::from(comparison.width) * u64::from(comparison.height),
                        comparison.max_channel_error,
                        comparison.mean_absolute_error
                    ));
                }
                Err(error) => {
                    ui.colored_label(
                        Color32::from_rgb(210, 75, 55),
                        RichText::new("AE reference comparison unavailable").strong(),
                    );
                    ui.label(error);
                }
            });
        }
        if let Some(diagnostics) = &self.render_diagnostics {
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Effect render diagnostics").strong());
                    ui.monospace(format!(
                        "{} / {} / {}",
                        diagnostics.render_path,
                        diagnostics.pixel_format,
                        diagnostics.worker_classification
                    ));
                });
                if diagnostics.gpu_fallback_used {
                    ui.colored_label(
                        Color32::from_rgb(215, 145, 40),
                        format!(
                            "GPU attempt {} at {}; output rejected, fresh CPU worker succeeded",
                            diagnostics
                                .gpu_attempt_classification
                                .as_deref()
                                .unwrap_or("failed"),
                            diagnostics
                                .gpu_failure_stage
                                .as_deref()
                                .unwrap_or("unknown stage")
                        ),
                    );
                }
                ui.collapsing("Final selector timeline", |ui| {
                    for stage in &diagnostics.final_stages {
                        ui.monospace(stage);
                    }
                });
                if !diagnostics.gpu_stages.is_empty() {
                    ui.collapsing("Rejected GPU selector timeline", |ui| {
                        for stage in &diagnostics.gpu_stages {
                            ui.monospace(stage);
                        }
                    });
                }
            });
        }
        if let Some(diagnostics) = &self.failure_diagnostics {
            ui.group(|ui| {
                let worker_succeeded = diagnostics.classification == "ok";
                ui.colored_label(
                    if worker_succeeded {
                        Color32::from_rgb(205, 135, 35)
                    } else {
                        Color32::from_rgb(210, 75, 55)
                    },
                    RichText::new(if worker_succeeded {
                        "Effect worker succeeded; host validation stopped the result"
                    } else {
                        "Effect worker failed safely"
                    })
                    .strong(),
                );
                ui.monospace(format!(
                    "classification={} stage={} selector_error={} exit={} elapsed={}ms",
                    diagnostics.classification,
                    diagnostics.failure_stage.as_deref().unwrap_or("unknown"),
                    diagnostics
                        .selector_error
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "unknown".into()),
                    diagnostics
                        .exit_code
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "unknown".into()),
                    diagnostics
                        .elapsed_ms
                        .map(|value| value.to_string())
                        .unwrap_or_else(|| "unknown".into()),
                ));
                if let Some(selector) = &diagnostics.last_seh_selector {
                    ui.monospace(format!(
                        "seh_selector={} seh_error={} exception_code={}",
                        selector,
                        diagnostics
                            .last_seh_error
                            .map(|value| value.to_string())
                            .unwrap_or_else(|| "unknown".into()),
                        diagnostics
                            .last_seh_exception_code
                            .map(|value| format!("0x{value:08X}"))
                            .unwrap_or_else(|| "unknown".into()),
                    ));
                }
                if !diagnostics.missing_suites.is_empty() {
                    ui.label(RichText::new("Missing suites").strong());
                    for suite in &diagnostics.missing_suites {
                        ui.monospace(format!("suite:{}@{}", suite.name, suite.version));
                    }
                }
                ui.collapsing("Completed selector timeline", |ui| {
                    for stage in &diagnostics.stages {
                        ui.monospace(stage);
                    }
                });
            });
        }
        if !self.matrix_results.is_empty() {
            ui.group(|ui| {
                ui.label(RichText::new("Effect compatibility matrix").strong());
                egui::Grid::new("effect_compatibility_matrix")
                    .striped(true)
                    .show(ui, |ui| {
                        ui.label("Path");
                        ui.label("Depth");
                        ui.label("Result");
                        ui.label("Details");
                        ui.end_row();
                        for case in &self.matrix_results {
                            ui.monospace(&case.render_path);
                            ui.monospace(&case.pixel_format);
                            if case.passed {
                                ui.colored_label(Color32::from_rgb(30, 150, 95), "PASS");
                                let relation = match (
                                    case.output_relation.as_deref(),
                                    case.differing_input_pixels,
                                ) {
                                    (Some("pixels_changed"), Some(count)) => {
                                        format!("pixels changed: {count}")
                                    }
                                    (Some(value), _) => value.replace('_', " "),
                                    _ => case.output_png.clone().unwrap_or_default(),
                                };
                                ui.monospace(relation);
                            } else if !case.applicable {
                                ui.colored_label(Color32::from_rgb(215, 145, 40), "UNSUPPORTED");
                                ui.monospace("AEX did not advertise this pixel depth");
                            } else {
                                ui.colored_label(Color32::from_rgb(210, 75, 55), "FAIL");
                                let mut details = format!(
                                    "{} / {} / error {}",
                                    case.classification,
                                    case.failure_stage.as_deref().unwrap_or("unknown"),
                                    case.selector_error
                                        .map(|value| value.to_string())
                                        .unwrap_or_else(|| "unknown".into())
                                );
                                if let Some(error) = &case.error {
                                    details.push_str(" / ");
                                    details.push_str(error);
                                }
                                ui.monospace(details);
                            }
                            ui.end_row();
                        }
                    });
            });
        }
        egui::ScrollArea::vertical()
            .max_height(220.0)
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.report)
                        .font(egui::TextStyle::Monospace)
                        .desired_width(f32::INFINITY),
                );
            });
    }
}
