use eframe::egui;

use egui_shadcn::{
    Button as ShadcnButton, ButtonSize, ButtonStyle, ButtonVariant, ColorPalette, ControlSize,
    ControlVariant, ShadcnBaseColor, Theme, checkbox,
};

const GEN_INTERFACE_JP_REGULAR: &[u8] =
    include_bytes!("../../assets/fonts/GenInterfaceJP-Regular.ttf");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum UiLanguage {
    #[default]
    English,
    Japanese,
}

#[derive(Clone, Debug)]
pub(super) struct AexUiKit {
    pub(super) theme: Theme,
    pub(super) dark_mode: bool,
    pub(super) language: UiLanguage,
    fonts_installed: bool,
}

impl Default for AexUiKit {
    fn default() -> Self {
        Self {
            theme: Theme::new(studio_palette(true)),
            dark_mode: true,
            language: UiLanguage::English,
            fonts_installed: false,
        }
    }
}

fn studio_palette(dark_mode: bool) -> ColorPalette {
    let mut palette = if dark_mode {
        ColorPalette::shadcn_dark(ShadcnBaseColor::Neutral)
    } else {
        ColorPalette::shadcn_light(ShadcnBaseColor::Neutral)
    };
    if dark_mode {
        palette.background = egui::Color32::from_rgb(20, 22, 27);
        palette.foreground = egui::Color32::from_rgb(236, 238, 242);
        palette.card = egui::Color32::from_rgb(26, 29, 36);
        palette.card_foreground = palette.foreground;
        palette.popover = egui::Color32::from_rgb(28, 31, 39);
        palette.popover_foreground = palette.foreground;
        palette.primary = egui::Color32::from_rgb(59, 130, 246);
        palette.primary_foreground = egui::Color32::from_rgb(255, 255, 255);
        palette.secondary = egui::Color32::from_rgb(35, 39, 49);
        palette.secondary_foreground = egui::Color32::from_rgb(226, 230, 238);
        palette.muted = egui::Color32::from_rgb(31, 35, 44);
        palette.muted_foreground = egui::Color32::from_rgb(142, 150, 166);
        palette.accent = egui::Color32::from_rgb(42, 47, 59);
        palette.accent_foreground = palette.foreground;
        palette.border = egui::Color32::from_rgb(46, 51, 64);
        palette.input = egui::Color32::from_rgb(46, 51, 64);
        palette.ring = egui::Color32::from_rgb(96, 165, 250);
    } else {
        palette.background = egui::Color32::from_rgb(245, 246, 249);
        palette.foreground = egui::Color32::from_rgb(20, 23, 31);
        palette.card = egui::Color32::from_rgb(255, 255, 255);
        palette.card_foreground = palette.foreground;
        palette.popover = egui::Color32::from_rgb(255, 255, 255);
        palette.popover_foreground = palette.foreground;
        palette.primary = egui::Color32::from_rgb(37, 99, 235);
        palette.primary_foreground = egui::Color32::from_rgb(255, 255, 255);
        palette.secondary = egui::Color32::from_rgb(232, 235, 242);
        palette.secondary_foreground = egui::Color32::from_rgb(28, 32, 42);
        palette.muted = egui::Color32::from_rgb(236, 239, 245);
        palette.muted_foreground = egui::Color32::from_rgb(93, 101, 117);
        palette.accent = egui::Color32::from_rgb(226, 230, 239);
        palette.accent_foreground = palette.foreground;
        palette.border = egui::Color32::from_rgb(212, 217, 228);
        palette.input = egui::Color32::from_rgb(212, 217, 228);
        palette.ring = egui::Color32::from_rgb(59, 130, 246);
    }
    palette
}

impl AexUiKit {
    pub(super) fn install(&mut self, ctx: &egui::Context) {
        if !self.fonts_installed {
            self.install_fonts(ctx);
            self.fonts_installed = true;
        }
        let palette = &self.theme.palette;
        let mut visuals = if self.dark_mode {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        visuals.panel_fill = palette.background;
        visuals.window_fill = palette.card;
        visuals.extreme_bg_color = if self.dark_mode {
            egui::Color32::from_rgb(13, 15, 19)
        } else {
            egui::Color32::from_rgb(228, 231, 238)
        };
        visuals.faint_bg_color = palette.muted;
        visuals.selection.bg_fill = palette.primary;
        visuals.selection.stroke = egui::Stroke::new(1.0, palette.primary_foreground);
        visuals.window_corner_radius = egui::CornerRadius::same(10);
        visuals.menu_corner_radius = egui::CornerRadius::same(8);
        visuals.window_stroke = egui::Stroke::new(1.0, palette.border);

        visuals.widgets.noninteractive.bg_fill = palette.background;
        visuals.widgets.noninteractive.weak_bg_fill = palette.muted;
        visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, palette.border);
        visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, palette.foreground);
        visuals.widgets.noninteractive.corner_radius = egui::CornerRadius::same(6);

        visuals.widgets.inactive.bg_fill = palette.secondary;
        visuals.widgets.inactive.weak_bg_fill = palette.muted;
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, palette.border);
        visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, palette.secondary_foreground);
        visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(6);

        visuals.widgets.hovered.bg_fill = palette.accent;
        visuals.widgets.hovered.weak_bg_fill = palette.accent;
        visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, palette.ring);
        visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, palette.foreground);
        visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(6);

        visuals.widgets.active.bg_fill = palette.primary;
        visuals.widgets.active.weak_bg_fill = palette.primary;
        visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0, palette.ring);
        visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0, palette.primary_foreground);
        visuals.widgets.active.corner_radius = egui::CornerRadius::same(6);

        ctx.set_visuals(visuals);
        ctx.style_mut(|style| {
            style.spacing.item_spacing = egui::vec2(8.0, 6.0);
            style.spacing.button_padding = egui::vec2(10.0, 5.0);
            style.spacing.slider_width = 160.0;
            style.spacing.scroll = egui::style::ScrollStyle::thin();
            style.text_styles.insert(
                egui::TextStyle::Body,
                egui::FontId::new(13.0, egui::FontFamily::Proportional),
            );
            style.text_styles.insert(
                egui::TextStyle::Button,
                egui::FontId::new(12.5, egui::FontFamily::Proportional),
            );
            style.text_styles.insert(
                egui::TextStyle::Small,
                egui::FontId::new(11.5, egui::FontFamily::Proportional),
            );
            style.text_styles.insert(
                egui::TextStyle::Monospace,
                egui::FontId::new(12.0, egui::FontFamily::Monospace),
            );
            style.text_styles.insert(
                egui::TextStyle::Heading,
                egui::FontId::new(15.5, egui::FontFamily::Proportional),
            );
        });
    }

    fn install_fonts(&self, ctx: &egui::Context) {
        // Bundle Gen Interface JP (Inter + Noto Sans JP, SIL OFL 1.1) as the
        // primary unified UI typeface so Latin and Japanese glyphs share one
        // baseline, x-height, and optical centering across Windows and macOS.
        ctx.add_font(egui::epaint::text::FontInsert::new(
            "gen-interface-jp-regular",
            egui::FontData::from_static(GEN_INTERFACE_JP_REGULAR),
            vec![
                egui::epaint::text::InsertFontFamily {
                    family: egui::FontFamily::Proportional,
                    priority: egui::epaint::text::FontPriority::Highest,
                },
                egui::epaint::text::InsertFontFamily {
                    family: egui::FontFamily::Monospace,
                    priority: egui::epaint::text::FontPriority::Lowest,
                },
            ],
        ));

        let mono_candidates = [
            r"C:\Windows\Fonts\CascadiaMono.ttf",
            r"C:\Windows\Fonts\consola.ttf",
            "/System/Library/Fonts/SFNSMono.ttf",
            "/System/Library/Fonts/Menlo.ttc",
        ];
        if let Some(bytes) = mono_candidates
            .iter()
            .find_map(|path| std::fs::read(path).ok())
        {
            ctx.add_font(egui::epaint::text::FontInsert::new(
                "aexcompat-ui-mono",
                egui::FontData::from_owned(bytes),
                vec![egui::epaint::text::InsertFontFamily {
                    family: egui::FontFamily::Monospace,
                    priority: egui::epaint::text::FontPriority::Highest,
                }],
            ));
        }
    }

    pub(super) fn toggle_color_mode(&mut self) {
        self.dark_mode = !self.dark_mode;
        self.theme = Theme::new(studio_palette(self.dark_mode));
    }

    pub(super) fn set_language(&mut self, language: UiLanguage) {
        self.language = language;
    }

    pub(super) fn language_is(&self, language: UiLanguage) -> bool {
        self.language == language
    }

    pub(super) fn text(&self, english: &'static str, japanese: &'static str) -> &'static str {
        match self.language {
            UiLanguage::English => english,
            UiLanguage::Japanese => japanese,
        }
    }

    pub(super) fn status_text<'a>(&self, status: &'a str) -> std::borrow::Cow<'a, str> {
        if self.language == UiLanguage::English {
            return status.into();
        }
        let translated = match status {
            "Select an AEX file. Effect Controls inspection runs in an isolated worker." => {
                "AEXファイルを選択してください。エフェクトコントロールは隔離ワーカーで検査されます。"
            }
            "Computing AEX identity..." => "AEXの識別情報を確認しています...",
            "Loading Effect Controls..." => "エフェクトコントロールを読み込んでいます...",
            "Input image loaded. Ready to render." => {
                "入力画像を読み込みました。レンダーできます。"
            }
            "Input image could not be decoded." => "入力画像をデコードできませんでした。",
            "Image drop ignored while a native task is running." => {
                "処理中のため画像のドロップを受け付けませんでした。"
            }
            "Drop exactly one supported image file." => {
                "対応している画像ファイルを1枚だけドロップしてください。"
            }
            "Audio input selected. Ready to render." => {
                "音声入力を選択しました。レンダーできます。"
            }
            "AE reference image loaded." => "AE参照画像を読み込みました。",
            "AE reference image could not be decoded." => "AE参照画像をデコードできませんでした。",
            "AEX identity is unchanged." => "AEXの識別情報に変更はありません。",
            "Could not reload the selected AEX." => "選択したAEXを再読み込みできませんでした。",
            "Rendering through the resident session..." => "常駐セッションでレンダーしています...",
            "Rendering in an isolated worker..." => "隔離ワーカーでレンダーしています...",
            "Rendering audio in an isolated worker..." => {
                "隔離ワーカーで音声をレンダーしています..."
            }
            "Completed" => "完了しました",
            "Failed safely" => "安全に停止しました",
            "AEX output ready." => "AEX出力を表示しました。",
            "AEX output could not be loaded." => "AEX出力を読み込めませんでした。",
            "Required render worker is missing or unreadable." => {
                "必要なレンダーワーカーが見つからないか、読み込めません。"
            }
            "Dependency list cleared." => "依存DLL一覧を消去しました。",
            "Effect Controls inspection has invalid dependency folders." => {
                "依存フォルダーが無効なため、エフェクトコントロールを検査できません。"
            }
            "Render blocked: dependency folders are invalid." => {
                "依存フォルダーが無効なため、レンダーを停止しました。"
            }
            "Effect Controls capability inspection failed safely; rendering is blocked." => {
                "エフェクトコントロールの機能検査が安全に停止しました。レンダーは無効です。"
            }
            "Effect Controls loaded, but this AEX cannot render on macOS because it has dependency DLLs." => {
                "エフェクトコントロールを読み込みましたが、依存 DLL があるためこの AEX は macOS では描画できません。"
            }
            _ => return status.into(),
        };
        translated.into()
    }

    pub(super) fn muted_foreground(&self) -> egui::Color32 {
        self.theme.palette.muted_foreground
    }

    pub(super) fn success_foreground(&self) -> egui::Color32 {
        if self.dark_mode {
            egui::Color32::from_rgb(100, 205, 150)
        } else {
            egui::Color32::from_rgb(24, 105, 65)
        }
    }

    pub(super) fn status_dot(&self, ui: &mut egui::Ui, ready: bool) {
        let color = if ready {
            self.success_foreground()
        } else {
            self.theme.palette.border
        };
        let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 3.5, color);
    }

    pub(super) fn warning_banner(&self, ui: &mut egui::Ui, message: &str) {
        let (fill, stroke, text_color) = if self.dark_mode {
            (
                egui::Color32::from_rgba_unmultiplied(217, 119, 6, 28),
                egui::Color32::from_rgba_unmultiplied(245, 158, 11, 110),
                egui::Color32::from_rgb(252, 211, 77),
            )
        } else {
            (
                egui::Color32::from_rgb(254, 243, 199),
                egui::Color32::from_rgb(245, 158, 11),
                egui::Color32::from_rgb(146, 64, 14),
            )
        };
        egui::Frame::NONE
            .fill(fill)
            .stroke(egui::Stroke::new(1.0, stroke))
            .corner_radius(egui::CornerRadius::same(6))
            .inner_margin(egui::Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.label(egui::RichText::new(message).size(12.0).color(text_color));
            });
    }

    pub(super) fn primary_button(
        &self,
        ui: &mut egui::Ui,
        label: impl Into<egui::WidgetText>,
        enabled: bool,
    ) -> egui::Response {
        self.button_with_variant(ui, label, enabled, ControlVariant::Primary, ControlSize::Md)
    }

    pub(super) fn compact_button(
        &self,
        ui: &mut egui::Ui,
        label: impl Into<egui::WidgetText>,
        enabled: bool,
    ) -> egui::Response {
        self.button_with_variant(
            ui,
            label,
            enabled,
            ControlVariant::Secondary,
            ControlSize::Sm,
        )
    }

    pub(super) fn compact_primary_button(
        &self,
        ui: &mut egui::Ui,
        label: impl Into<egui::WidgetText>,
        enabled: bool,
    ) -> egui::Response {
        self.button_with_variant(ui, label, enabled, ControlVariant::Primary, ControlSize::Sm)
    }

    pub(super) fn ghost_button(
        &self,
        ui: &mut egui::Ui,
        label: impl Into<egui::WidgetText>,
        enabled: bool,
    ) -> egui::Response {
        self.button_with_variant(ui, label, enabled, ControlVariant::Ghost, ControlSize::Sm)
    }

    pub(super) fn measure_md_button_width(&self, ui: &egui::Ui, label: &str) -> f32 {
        let button_size = ButtonSize::from(ControlSize::Md);
        let text_width = ui
            .painter()
            .layout_no_wrap(
                label.to_owned(),
                button_size.font(),
                self.theme.palette.foreground,
            )
            .rect
            .width();
        (text_width + button_size.padding_x() * 2.0).max(40.0)
    }

    pub(super) fn segmented_modes<const N: usize>(
        &self,
        ui: &mut egui::Ui,
        id_source: impl std::hash::Hash,
        selected: usize,
        items: [(&str, bool); N],
    ) -> Option<usize> {
        let height = 28.0;
        let inset = 2.0;
        let font = egui::FontId::proportional(12.0);
        let widths: Vec<f32> = items
            .iter()
            .map(|(label, _)| {
                let text_w = ui
                    .painter()
                    .layout_no_wrap(
                        (*label).to_owned(),
                        font.clone(),
                        self.theme.palette.foreground,
                    )
                    .rect
                    .width();
                (text_w + 22.0).max(58.0)
            })
            .collect();
        let total_width = widths.iter().sum::<f32>() + inset * 2.0;
        let (outer_rect, _) =
            ui.allocate_exact_size(egui::vec2(total_width, height), egui::Sense::hover());
        ui.painter().rect(
            outer_rect,
            7.0,
            self.theme.palette.muted,
            egui::Stroke::new(1.0, self.theme.palette.border),
            egui::StrokeKind::Inside,
        );

        let base_id = ui.make_persistent_id(id_source);
        let ui_enabled = ui.is_enabled();
        let mut clicked_index = None;
        let mut x = outer_rect.left() + inset;
        for (index, ((label, enabled), width)) in items.iter().zip(widths.iter()).enumerate() {
            let item_enabled = *enabled && ui_enabled;
            let seg_rect = egui::Rect::from_min_size(
                egui::pos2(x, outer_rect.top() + inset),
                egui::vec2(*width, height - inset * 2.0),
            );
            x += *width;
            let sense = if item_enabled {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            };
            let mut response = ui.interact(seg_rect, base_id.with(index), sense);
            if item_enabled {
                response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            }
            let is_selected = index == selected;
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Button,
                    item_enabled,
                    is_selected,
                    *label,
                )
            });
            if is_selected {
                ui.painter().rect(
                    seg_rect,
                    5.0,
                    self.theme.palette.card,
                    egui::Stroke::new(1.0, self.theme.palette.border),
                    egui::StrokeKind::Inside,
                );
            } else if item_enabled && response.hovered() {
                ui.painter()
                    .rect_filled(seg_rect, 5.0, self.theme.palette.accent);
            }
            if response.has_focus() {
                ui.painter().rect_stroke(
                    seg_rect,
                    5.0,
                    egui::Stroke::new(1.5, self.theme.palette.ring),
                    egui::StrokeKind::Inside,
                );
            }
            let text_color = if !item_enabled {
                self.theme.palette.muted_foreground.gamma_multiply(0.55)
            } else if is_selected {
                self.theme.palette.foreground
            } else {
                self.theme.palette.secondary_foreground
            };
            ui.painter().text(
                seg_rect.center(),
                egui::Align2::CENTER_CENTER,
                *label,
                font.clone(),
                text_color,
            );
            if item_enabled && response.clicked() {
                clicked_index = Some(index);
            }
        }
        clicked_index
    }

    pub(super) fn zoom_stepper(
        &self,
        ui: &mut egui::Ui,
        id_source: impl std::hash::Hash,
        zoom: f32,
        enabled: bool,
        reset_tooltip: &str,
    ) -> i8 {
        let effective_enabled = enabled && ui.is_enabled();
        let height = 28.0;
        let step_w = 28.0;
        let readout_w = 54.0;
        let total_w = step_w * 2.0 + readout_w;
        let (outer_rect, _) =
            ui.allocate_exact_size(egui::vec2(total_w, height), egui::Sense::hover());
        ui.painter().rect(
            outer_rect,
            7.0,
            self.theme.palette.muted,
            egui::Stroke::new(1.0, self.theme.palette.border),
            egui::StrokeKind::Inside,
        );

        let base_id = ui.make_persistent_id(id_source);
        let minus_rect =
            egui::Rect::from_min_size(outer_rect.min, egui::vec2(step_w, height)).shrink(1.0);
        let center_rect = egui::Rect::from_min_size(
            egui::pos2(outer_rect.left() + step_w, outer_rect.top()),
            egui::vec2(readout_w, height),
        )
        .shrink(1.0);
        let plus_rect = egui::Rect::from_min_size(
            egui::pos2(outer_rect.left() + step_w + readout_w, outer_rect.top()),
            egui::vec2(step_w, height),
        )
        .shrink(1.0);

        let sense = if effective_enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let mut minus_resp = ui.interact(minus_rect, base_id.with("minus"), sense);
        let mut center_resp = ui.interact(center_rect, base_id.with("reset"), sense);
        let mut plus_resp = ui.interact(plus_rect, base_id.with("plus"), sense);
        minus_resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, effective_enabled, "Zoom out")
        });
        center_resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, effective_enabled, reset_tooltip)
        });
        plus_resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, effective_enabled, "Zoom in")
        });
        if effective_enabled {
            minus_resp = minus_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            center_resp = center_resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(reset_tooltip);
            plus_resp = plus_resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        }

        if effective_enabled && minus_resp.hovered() {
            ui.painter()
                .rect_filled(minus_rect, 5.0, self.theme.palette.accent);
        }
        if effective_enabled && center_resp.hovered() {
            ui.painter()
                .rect_filled(center_rect, 4.0, self.theme.palette.accent);
        }
        if effective_enabled && plus_resp.hovered() {
            ui.painter()
                .rect_filled(plus_rect, 5.0, self.theme.palette.accent);
        }
        let focus_stroke = egui::Stroke::new(1.5, self.theme.palette.ring);
        if minus_resp.has_focus() {
            ui.painter()
                .rect_stroke(minus_rect, 5.0, focus_stroke, egui::StrokeKind::Inside);
        }
        if center_resp.has_focus() {
            ui.painter()
                .rect_stroke(center_rect, 4.0, focus_stroke, egui::StrokeKind::Inside);
        }
        if plus_resp.has_focus() {
            ui.painter()
                .rect_stroke(plus_rect, 5.0, focus_stroke, egui::StrokeKind::Inside);
        }

        // Hairline internal dividers
        let divider_stroke = egui::Stroke::new(1.0, self.theme.palette.border);
        let x1 = outer_rect.left() + step_w;
        let x2 = x1 + readout_w;
        ui.painter().line_segment(
            [
                egui::pos2(x1, outer_rect.top() + 5.0),
                egui::pos2(x1, outer_rect.bottom() - 5.0),
            ],
            divider_stroke,
        );
        ui.painter().line_segment(
            [
                egui::pos2(x2, outer_rect.top() + 5.0),
                egui::pos2(x2, outer_rect.bottom() - 5.0),
            ],
            divider_stroke,
        );

        let fg = if effective_enabled {
            self.theme.palette.foreground
        } else {
            self.theme.palette.muted_foreground.gamma_multiply(0.55)
        };
        ui.painter().text(
            minus_rect.center(),
            egui::Align2::CENTER_CENTER,
            "−",
            egui::FontId::proportional(13.5),
            fg,
        );
        ui.painter().text(
            center_rect.center(),
            egui::Align2::CENTER_CENTER,
            format!("{:.0}%", zoom * 100.0),
            egui::FontId::monospace(11.5),
            fg,
        );
        ui.painter().text(
            plus_rect.center(),
            egui::Align2::CENTER_CENTER,
            "+",
            egui::FontId::proportional(13.5),
            fg,
        );

        if effective_enabled && minus_resp.clicked() {
            -1
        } else if effective_enabled && plus_resp.clicked() {
            1
        } else if effective_enabled && center_resp.clicked() {
            2
        } else {
            0
        }
    }

    pub(super) fn segmented_toggle(
        &self,
        ui: &mut egui::Ui,
        id_source: impl std::hash::Hash,
        checked: bool,
        off_label: &str,
        on_label: &str,
    ) -> egui::Response {
        let desired_size = egui::vec2(82.0, 28.0);
        let rect = ui.allocate_space(desired_size).1;
        let id = ui.make_persistent_id(id_source);
        let enabled = ui.is_enabled();
        let mut response = ui.interact(rect, id, egui::Sense::click());
        if enabled {
            response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        let accessible_label = format!("{off_label}/{on_label}");
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::Checkbox,
                enabled,
                checked,
                accessible_label.clone(),
            )
        });
        let progress = ui.ctx().animate_bool_with_time(response.id, checked, 0.18);
        let visuals = ui.style().interact(&response);
        let border_stroke = if response.has_focus() {
            egui::Stroke::new(1.5, self.theme.palette.ring)
        } else {
            visuals.bg_stroke
        };
        ui.painter().rect(
            response.rect,
            8.0,
            self.theme.palette.muted,
            border_stroke,
            egui::StrokeKind::Inside,
        );

        let inset = 3.0;
        let segment_width = (response.rect.width() - inset * 2.0) * 0.5;
        let left = response.rect.left() + inset + segment_width * progress;
        let thumb = egui::Rect::from_min_size(
            egui::pos2(left, response.rect.top() + inset),
            egui::vec2(segment_width, response.rect.height() - inset * 2.0),
        );
        ui.painter()
            .rect_filled(thumb, 6.0, self.theme.palette.background);

        let font = egui::FontId::proportional(12.0);
        let active = self.theme.palette.foreground;
        let inactive = self.theme.palette.muted_foreground;
        let left_center = egui::pos2(
            response.rect.left() + inset + segment_width * 0.5,
            response.rect.center().y,
        );
        let right_center = egui::pos2(left_center.x + segment_width, left_center.y);
        ui.painter().text(
            left_center,
            egui::Align2::CENTER_CENTER,
            off_label,
            font.clone(),
            if checked { inactive } else { active },
        );
        ui.painter().text(
            right_center,
            egui::Align2::CENTER_CENTER,
            on_label,
            font,
            if checked { active } else { inactive },
        );
        response
    }

    #[cfg(test)]
    fn modern_slider(
        &self,
        ui: &mut egui::Ui,
        value: &mut f64,
        range: std::ops::RangeInclusive<f64>,
        accessible_label: &str,
    ) -> egui::Response {
        crate::shared_ui::modern_slider(ui, value, range, accessible_label)
    }

    pub(super) fn checkbox(
        &self,
        ui: &mut egui::Ui,
        checked: &mut bool,
        label: impl Into<egui::WidgetText>,
        enabled: bool,
    ) -> egui::Response {
        ui.add_enabled_ui(enabled, |ui| {
            checkbox(
                ui,
                &self.theme,
                checked,
                label,
                ControlVariant::Secondary,
                ControlSize::Sm,
                enabled,
            )
        })
        .inner
    }

    fn button_with_variant(
        &self,
        ui: &mut egui::Ui,
        label: impl Into<egui::WidgetText>,
        enabled: bool,
        variant: ControlVariant,
        size: ControlSize,
    ) -> egui::Response {
        let label = label.into();
        let accessible_label = label.text().to_owned();
        let button_size = ButtonSize::from(size);
        let text_width = ui
            .painter()
            .layout_no_wrap(
                accessible_label.clone(),
                button_size.font(),
                self.theme.palette.foreground,
            )
            .rect
            .width();
        let min_width = (text_width + button_size.padding_x() * 2.0).max(40.0);
        let disabled_style = (!enabled).then(|| self.disabled_button_style(variant));
        let render = |ui: &mut egui::Ui| {
            let mut button = ShadcnButton::new(label)
                .variant(ButtonVariant::from(variant))
                .size(button_size)
                .min_width(min_width)
                .enabled(enabled);
            if let Some(style) = disabled_style {
                button = button.style(style);
            }
            button.show(ui, &self.theme)
        };
        let response = if enabled {
            render(ui)
        } else {
            ui.add_enabled_ui(false, render).inner
        };
        let response = if enabled {
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            response
        };
        let response_enabled = response.enabled();
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                response_enabled,
                accessible_label.clone(),
            )
        });
        response
    }

    fn disabled_button_style(&self, variant: ControlVariant) -> ButtonStyle {
        let mut style =
            ButtonStyle::from_variant(&self.theme.palette, ButtonVariant::from(variant));
        let (background, foreground, border) = if self.dark_mode {
            (
                egui::Color32::from_rgb(50, 50, 55),
                egui::Color32::from_rgb(158, 158, 166),
                egui::Color32::from_rgb(76, 76, 84),
            )
        } else {
            (
                egui::Color32::from_rgb(226, 226, 230),
                egui::Color32::from_rgb(104, 104, 112),
                egui::Color32::from_rgb(194, 194, 201),
            )
        };
        style.bg = background;
        style.bg_hover = background;
        style.bg_active = background;
        style.text = foreground;
        style.text_hover = foreground;
        style.text_active = foreground;
        style.border = border;
        style.border_hover = border;
        style.disabled_opacity = 1.0;
        style
    }

    pub(super) fn secondary_button(
        &self,
        ui: &mut egui::Ui,
        label: impl Into<egui::WidgetText>,
        enabled: bool,
    ) -> egui::Response {
        self.button_with_variant(
            ui,
            label,
            enabled,
            ControlVariant::Secondary,
            ControlSize::Md,
        )
    }
}

#[cfg(test)]
mod ui_kit_tests {
    use super::*;

    #[test]
    fn disabled_shadcn_buttons_are_non_interactive() {
        egui::__run_test_ui(|ui| {
            let kit = AexUiKit::default();
            let primary = kit.primary_button(ui, "Primary", false);
            let secondary = kit.secondary_button(ui, "Secondary", false);

            assert!(!primary.enabled());
            assert!(!primary.clicked());
            assert!(!secondary.enabled());
            assert!(!secondary.clicked());
        });
    }

    #[test]
    fn modern_slider_is_shared_bounded_and_disabled_with_its_ui() {
        egui::__run_test_ui(|ui| {
            let kit = AexUiKit::default();
            let mut value = 25.0;
            let response = kit.modern_slider(ui, &mut value, 0.0..=100.0, "Amount");
            assert!(response.enabled());
            assert_eq!(value, 25.0);
            assert!(response.rect.height() >= 28.0);

            value = 150.0;
            let disabled = ui
                .add_enabled_ui(false, |ui| {
                    kit.modern_slider(ui, &mut value, 0.0..=100.0, "Amount")
                })
                .inner;
            assert!(!disabled.enabled());
            assert_eq!(value, 150.0);
            assert!(!disabled.changed());
        });
    }

    #[test]
    fn focused_modern_slider_ignores_arrow_keys_after_becoming_disabled() {
        let ctx = egui::Context::default();
        let mut value = 25.0;
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let response =
                    AexUiKit::default().modern_slider(ui, &mut value, 0.0..=100.0, "Amount");
                response.request_focus();
            });
        });

        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::ArrowRight,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let mut changed = true;
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                changed = ui
                    .add_enabled_ui(false, |ui| {
                        AexUiKit::default().modern_slider(ui, &mut value, 0.0..=100.0, "Amount")
                    })
                    .inner
                    .changed();
            });
        });

        assert_eq!(value, 25.0);
        assert!(!changed);
    }

    #[test]
    fn focused_modern_slider_supports_vertical_arrows_and_range_endpoints() {
        for (key, expected) in [
            (egui::Key::ArrowUp, 26.0),
            (egui::Key::ArrowDown, 24.0),
            (egui::Key::Home, 0.0),
            (egui::Key::End, 100.0),
        ] {
            let ctx = egui::Context::default();
            let mut value = 25.0;
            let _ = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    AexUiKit::default()
                        .modern_slider(ui, &mut value, 0.0..=100.0, "Amount")
                        .request_focus();
                });
            });
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            };
            let mut changed = false;
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    changed = AexUiKit::default()
                        .modern_slider(ui, &mut value, 0.0..=100.0, "Amount")
                        .changed();
                });
            });
            assert_eq!(value, expected);
            assert!(changed);
        }
    }

    #[test]
    fn modern_slider_accepts_accesskit_set_value_and_keeps_focus_for_repeated_arrows() {
        let ctx = egui::Context::default();
        let mut value = 25.0;
        let mut slider_id = egui::Id::NULL;
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let response =
                    AexUiKit::default().modern_slider(ui, &mut value, 0.0..=100.0, "Amount");
                slider_id = response.id;
                response.request_focus();
            });
        });

        for expected in [26.0, 27.0] {
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::ArrowUp,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    assert!(
                        AexUiKit::default()
                            .modern_slider(ui, &mut value, 0.0..=100.0, "Amount")
                            .changed()
                    );
                });
            });
            assert_eq!(value, expected);
            assert!(ctx.memory(|memory| memory.has_focus(slider_id)));
        }

        ctx.memory_mut(|memory| memory.surrender_focus(slider_id));
        assert!(!ctx.memory(|memory| memory.has_focus(slider_id)));

        let input = egui::RawInput {
            events: vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::SetValue,
                    target: slider_id.value().into(),
                    data: Some(egui::accesskit::ActionData::NumericValue(75.0)),
                },
            )],
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert!(
                    AexUiKit::default()
                        .modern_slider(ui, &mut value, 0.0..=100.0, "Amount")
                        .changed()
                );
            });
        });
        assert_eq!(value, 75.0);
    }

    #[test]
    fn segmented_modes_and_zoom_stepper_respect_disabled_state() {
        fn click_input(pos: egui::Pos2) -> egui::RawInput {
            egui::RawInput {
                events: vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            }
        }

        let ctx = egui::Context::default();
        let kit = AexUiKit::default();
        let mut modes_rect = egui::Rect::NOTHING;
        let mut stepper_rect = egui::Rect::NOTHING;
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                modes_rect = ui
                    .scope(|ui| {
                        let _ = kit.segmented_modes(
                            ui,
                            "test-modes",
                            0,
                            [("Before", true), ("After", false), ("Split", true)],
                        );
                    })
                    .response
                    .rect;
                stepper_rect = ui
                    .scope(|ui| {
                        let _ = kit.zoom_stepper(ui, "test-zoom", 1.0, false, "Reset to Fit");
                    })
                    .response
                    .rect;
            });
        });

        // Clicking disabled middle segment ("After") must not fire.
        let mut clicked = Some(99);
        let _ = ctx.run(click_input(modes_rect.center()), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                clicked = kit.segmented_modes(
                    ui,
                    "test-modes",
                    0,
                    [("Before", true), ("After", false), ("Split", true)],
                );
            });
        });
        assert_eq!(clicked, None);

        // Clicking enabled right segment ("Split") must return index 2.
        let split_pos = egui::pos2(modes_rect.right() - 16.0, modes_rect.center().y);
        let _ = ctx.run(click_input(split_pos), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                clicked = kit.segmented_modes(
                    ui,
                    "test-modes",
                    0,
                    [("Before", true), ("After", false), ("Split", true)],
                );
            });
        });
        assert_eq!(clicked, Some(2));

        // Clicking disabled zoom stepper "+" must return 0.
        let plus_pos = egui::pos2(stepper_rect.right() - 10.0, stepper_rect.center().y);
        let mut step = 99;
        let _ = ctx.run(click_input(plus_pos), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = kit.segmented_modes(
                    ui,
                    "test-modes",
                    0,
                    [("Before", true), ("After", false), ("Split", true)],
                );
                step = kit.zoom_stepper(ui, "test-zoom", 1.0, false, "Reset to Fit");
            });
        });
        assert_eq!(step, 0);

        // Enable zoom stepper for one layout frame so egui registers click sense,
        // then clicking "+" must return 1.
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = kit.segmented_modes(
                    ui,
                    "test-modes",
                    0,
                    [("Before", true), ("After", false), ("Split", true)],
                );
                let _ = kit.zoom_stepper(ui, "test-zoom", 1.0, true, "Reset to Fit");
            });
        });
        let _ = ctx.run(click_input(plus_pos), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = kit.segmented_modes(
                    ui,
                    "test-modes",
                    0,
                    [("Before", true), ("After", false), ("Split", true)],
                );
                step = kit.zoom_stepper(ui, "test-zoom", 1.0, true, "Reset to Fit");
            });
        });
        assert_eq!(step, 1);

        // Inverted / NaN slider bounds must not panic.
        let mut inverted_val = 5.0;
        let mut nan_val = 1.0;
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = kit.modern_slider(ui, &mut inverted_val, 10.0..=0.0, "Inverted");
                let _ = kit.modern_slider(ui, &mut nan_val, f64::NAN..=10.0, "NaN");
            });
        });
        assert_eq!(inverted_val, 5.0);
        assert_eq!(nan_val, 1.0);
    }

    #[test]
    fn install_registers_bundled_gen_interface_jp_font() {
        // Confirm default egui fonts lack CJK glyphs before installation.
        let default_ctx = egui::Context::default();
        let _ = default_ctx.run(Default::default(), |_| {});
        assert!(!default_ctx.fonts_mut(|fonts| {
            fonts.has_glyphs(&egui::FontId::proportional(13.0), "適用後")
        }));

        let ctx = egui::Context::default();
        let mut kit = AexUiKit::default();
        kit.install(&ctx);
        let _ = ctx.run(Default::default(), |_| {});

        ctx.fonts(|fonts| {
            let defs = fonts.definitions();
            assert!(defs.font_data.contains_key("gen-interface-jp-regular"));
            let proportional = defs
                .families
                .get(&egui::FontFamily::Proportional)
                .expect("Proportional family");
            assert_eq!(
                proportional.first().map(String::as_str),
                Some("gen-interface-jp-regular"),
            );
            let monospace = defs
                .families
                .get(&egui::FontFamily::Monospace)
                .expect("Monospace family");
            assert_eq!(
                monospace.last().map(String::as_str),
                Some("gen-interface-jp-regular"),
            );
            assert_ne!(
                monospace.first().map(String::as_str),
                Some("gen-interface-jp-regular"),
            );
        });

        ctx.fonts_mut(|fonts| {
            assert!(fonts.has_glyphs(&egui::FontId::proportional(13.0), "AEXCompat 適用後 100%",));
            assert!(fonts.has_glyphs(&egui::FontId::monospace(12.0), "適用後"));
        });
    }
}
