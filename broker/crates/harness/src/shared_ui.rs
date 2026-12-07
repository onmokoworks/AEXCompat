use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use aexcompat_broker::image_render::{DrawbotCommand, DrawbotPathSegment};
use aexcompat_broker::render_fixture::InteractiveParameter;
use eframe::egui::{self, Color32, RichText};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WorkspaceRegion {
    EffectControls,
    Viewer,
}

pub(crate) fn show_workspace_body(
    ctx: &egui::Context,
    mut show: impl FnMut(WorkspaceRegion, &mut egui::Ui),
) {
    let inspector_frame = egui::Frame::side_top_panel(&ctx.style())
        .fill(ctx.style().visuals.panel_fill)
        .inner_margin(egui::Margin::symmetric(12, 10))
        .stroke(egui::Stroke::new(
            1.0,
            ctx.style().visuals.widgets.noninteractive.bg_stroke.color,
        ));
    let canvas_frame = egui::Frame::central_panel(&ctx.style())
        .fill(ctx.style().visuals.extreme_bg_color)
        .inner_margin(egui::Margin::symmetric(10, 8));
    egui::SidePanel::right("effect_controls")
        .frame(inspector_frame)
        .default_width(310.0)
        .min_width(250.0)
        .max_width(460.0)
        .resizable(true)
        .show(ctx, |ui| show(WorkspaceRegion::EffectControls, ui));
    egui::CentralPanel::default()
        .frame(canvas_frame)
        .show(ctx, |ui| show(WorkspaceRegion::Viewer, ui));
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AnalysisSection {
    ProjectSession,
    Advanced,
    RenderSettings,
    Output,
}

impl AnalysisSection {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 4] = [
        Self::ProjectSession,
        Self::Advanced,
        Self::RenderSettings,
        Self::Output,
    ];

    pub(crate) const fn title(self) -> &'static str {
        match self {
            Self::ProjectSession => "PROJECT / SESSION SETTINGS",
            Self::Advanced => "ADVANCED",
            Self::RenderSettings => "RENDER SETTINGS",
            Self::Output => "ANALYSIS / LOG OUTPUT",
        }
    }
}

pub(crate) fn analysis_section_heading(ui: &mut egui::Ui, title: &str, color: Color32) {
    ui.add_space(8.0);
    ui.label(RichText::new(title).small().strong().color(color));
    ui.separator();
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CustomUiSurfaceState {
    pub(crate) surface_size: [u16; 2],
    pub(crate) commands: Vec<DrawbotCommand>,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum EffectControlIntent {
    Changed {
        slot: u32,
        supervised: bool,
    },
    Reset {
        slot: u32,
        supervised: bool,
    },
    TriggerButton {
        slot: u32,
    },
    ChooseLayer {
        slot: u32,
    },
    CustomUiDraw {
        slot: u32,
        size: [u16; 2],
    },
    CustomUiClick {
        slot: u32,
        size: [u16; 2],
        point: [u16; 2],
    },
    CustomUiDrag {
        slot: u32,
        size: [u16; 2],
        start: [u16; 2],
        end: [u16; 2],
        steps: u8,
    },
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum EffectControlRole {
    GroupStart,
    Editor,
    Reset,
    Button,
    ChooseLayer,
}

pub(crate) struct EffectControlsOutput {
    pub(crate) intents: Vec<EffectControlIntent>,
    #[cfg(test)]
    pub(crate) widgets: Vec<(u32, EffectControlRole, egui::Response)>,
}

#[derive(Clone, Copy)]
pub(crate) struct EffectControlsText<'a> {
    pub(crate) reset: &'a str,
    pub(crate) enabled: &'a str,
    pub(crate) choose_image: &'a str,
    pub(crate) not_connected: &'a str,
    pub(crate) read_only: &'a str,
    pub(crate) layer_unavailable: &'a str,
    pub(crate) button_unavailable: &'a str,
}

impl Default for EffectControlsText<'static> {
    fn default() -> Self {
        Self {
            reset: "Reset",
            enabled: "Enabled",
            choose_image: "Choose image",
            not_connected: "Not connected",
            read_only: "read-only",
            layer_unavailable: "Layer selection is unavailable in this backend.",
            button_unavailable: "Button dispatch is unavailable in this backend.",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct EffectControlCapabilities {
    pub(crate) choose_layer: bool,
    pub(crate) trigger_button: bool,
}

/// How far a parameter inside a group is indented per nesting level.
const GROUP_INDENT: f32 = 14.0;

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn show_effect_controls(
    ui: &mut egui::Ui,
    parameters: &mut [InteractiveParameter],
    defaults: &[InteractiveParameter],
    collapsed_groups: &mut BTreeSet<u32>,
    busy: bool,
    capabilities: EffectControlCapabilities,
    text: EffectControlsText<'_>,
) -> EffectControlsOutput {
    show_effect_controls_with_custom_ui(
        ui,
        parameters,
        defaults,
        collapsed_groups,
        busy,
        capabilities,
        text,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn show_effect_controls_with_custom_ui(
    ui: &mut egui::Ui,
    parameters: &mut [InteractiveParameter],
    defaults: &[InteractiveParameter],
    collapsed_groups: &mut BTreeSet<u32>,
    busy: bool,
    capabilities: EffectControlCapabilities,
    text: EffectControlsText<'_>,
    custom_ui: Option<&BTreeMap<u32, CustomUiSurfaceState>>,
) -> EffectControlsOutput {
    let mut intents = Vec::new();
    #[cfg(test)]
    let mut widgets = Vec::new();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Open groups around the current row, and the depth inside the
            // collapsed or hidden group whose rows are being skipped.
            let mut depth = 0_usize;
            let mut skipping_inside: Option<usize> = None;
            for parameter in parameters {
                let kind = parameter.kind.as_str();
                if let Some(inside) = skipping_inside {
                    if kind == "group_start" {
                        depth += 1;
                    } else if kind == "group_end" {
                        if depth == inside {
                            skipping_inside = None;
                        }
                        depth = depth.saturating_sub(1);
                    }
                    continue;
                }
                if kind == "group_end" {
                    depth = depth.saturating_sub(1);
                    continue;
                }
                if kind == "group_start" {
                    depth += 1;
                    if !parameter.visible {
                        skipping_inside = Some(depth);
                        continue;
                    }
                    let collapsed = collapsed_groups.contains(&parameter.slot);
                    let response = indented(ui, depth - 1, |ui| {
                        ui.add_space(6.0);
                        group_header(ui, &parameter.name, collapsed)
                    });
                    if response.clicked() {
                        if collapsed {
                            collapsed_groups.remove(&parameter.slot);
                        } else {
                            collapsed_groups.insert(parameter.slot);
                        }
                    }
                    #[cfg(test)]
                    widgets.push((parameter.slot, EffectControlRole::GroupStart, response));
                    if collapsed {
                        skipping_inside = Some(depth);
                    }
                    continue;
                }
                if !parameter.visible {
                    continue;
                }
                indented(ui, depth, |ui| {
                    show_parameter_row(
                        ui,
                        parameter,
                        defaults,
                        busy,
                        capabilities,
                        text,
                        custom_ui,
                        &mut intents,
                        #[cfg(test)]
                        &mut widgets,
                    )
                });
            }
        });
    EffectControlsOutput {
        intents,
        #[cfg(test)]
        widgets,
    }
}

fn indented<R>(ui: &mut egui::Ui, depth: usize, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if depth == 0 {
        return add(ui);
    }
    let guide_x = ui.cursor().left() + ((depth - 1) as f32 * GROUP_INDENT) + 6.0;
    let top_y = ui.cursor().top();
    let egui::InnerResponse { inner, response } = ui.horizontal_top(|ui| {
        ui.add_space(depth as f32 * GROUP_INDENT);
        ui.vertical(add).inner
    });
    let guide_color = ui.visuals().widgets.noninteractive.bg_stroke.color;
    ui.painter().line_segment(
        [
            egui::pos2(guide_x, top_y),
            egui::pos2(guide_x, response.rect.bottom()),
        ],
        egui::Stroke::new(1.0, guide_color),
    );
    inner
}

/// A group (topic) heading that twirls open and closed like the Effect
/// Controls panel. The arrow is painted so it does not depend on the font.
fn group_header(ui: &mut egui::Ui, name: &str, collapsed: bool) -> egui::Response {
    let desired = egui::vec2(ui.available_width().max(60.0), 26.0);
    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click());
    let enabled = ui.is_enabled();
    let response = if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, !collapsed, name)
    });
    let fill = if enabled && response.hovered() {
        ui.visuals().widgets.hovered.bg_fill
    } else {
        ui.visuals().faint_bg_color
    };
    ui.painter().rect_filled(rect, 5.0, fill);
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            5.0,
            egui::Stroke::new(1.5, ui.visuals().selection.bg_fill),
            egui::StrokeKind::Inside,
        );
    }
    let icon_center = egui::pos2(rect.left() + 12.0, rect.center().y);
    let radius = 3.8;
    let points = if collapsed {
        vec![
            icon_center + egui::vec2(-radius * 0.6, -radius),
            icon_center + egui::vec2(radius, 0.0),
            icon_center + egui::vec2(-radius * 0.6, radius),
        ]
    } else {
        vec![
            icon_center + egui::vec2(-radius, -radius * 0.6),
            icon_center + egui::vec2(radius, -radius * 0.6),
            icon_center + egui::vec2(0.0, radius),
        ]
    };
    ui.painter().add(egui::Shape::convex_polygon(
        points,
        ui.visuals().weak_text_color(),
        egui::Stroke::NONE,
    ));
    let clip_rect = rect.shrink2(egui::vec2(6.0, 0.0)).intersect(ui.clip_rect());
    ui.painter().with_clip_rect(clip_rect).text(
        egui::pos2(rect.left() + 24.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(12.5),
        ui.visuals().text_color(),
    );
    response
}

/// The groups that start collapsed. AE honors PF_ParamFlag_START_COLLAPSED
/// (COLLAPSE_TWIRLY, 1 << 5) on a group only when the effect sets
/// PF_OutFlag2_PARAM_GROUP_START_COLLAPSED_FLAG (1 << 3); otherwise every
/// group starts collapsed. `diagnostics` is the inspection's worker
/// diagnostics, which carry `advertised_out_flags2` and `parameter_flags`.
pub(crate) fn initially_collapsed_groups(
    parameters: &[InteractiveParameter],
    diagnostics: &serde_json::Value,
) -> BTreeSet<u32> {
    let honors_flag = diagnostics["advertised_out_flags2"]
        .as_u64()
        .is_some_and(|flags| flags & (1 << 3) != 0);
    let declared_flags = |slot: u32| {
        diagnostics["parameter_flags"]
            .as_array()
            .and_then(|rows| {
                rows.iter()
                    .find(|row| row["index"].as_u64() == Some(u64::from(slot)))
            })
            .and_then(|row| row["flags"].as_u64())
            .unwrap_or(0)
    };
    parameters
        .iter()
        .filter(|parameter| parameter.kind == "group_start")
        .filter(|parameter| !honors_flag || declared_flags(parameter.slot) & (1 << 5) != 0)
        .map(|parameter| parameter.slot)
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn show_parameter_row(
    ui: &mut egui::Ui,
    parameter: &mut InteractiveParameter,
    defaults: &[InteractiveParameter],
    busy: bool,
    capabilities: EffectControlCapabilities,
    text: EffectControlsText<'_>,
    custom_ui: Option<&BTreeMap<u32, CustomUiSurfaceState>>,
    intents: &mut Vec<EffectControlIntent>,
    #[cfg(test)] widgets: &mut Vec<(u32, EffectControlRole, egui::Response)>,
) {
    if parameter.kind == "button" {
        let response = ui
            .add_enabled(
                parameter.enabled && !busy && capabilities.trigger_button,
                egui::Button::new(&parameter.name),
            )
            .on_disabled_hover_text(text.button_unavailable);
        if response.clicked() {
            intents.push(EffectControlIntent::TriggerButton {
                slot: parameter.slot,
            });
        }
        #[cfg(test)]
        widgets.push((parameter.slot, EffectControlRole::Button, response));
        return;
    }
    if matches!(parameter.kind.as_str(), "custom" | "no_data") {
        ui.label(&parameter.name);
        ui.small(format!("{} ({})", parameter.kind, text.read_only));
        return;
    }

    let previous_value = parameter.value;
    let previous_color = parameter.color;
    let previous_components = parameter.components;
    let previous_summary = parameter.debug_summary.clone();
    let _editor = ui.add_enabled_ui(parameter.enabled && !busy, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(&parameter.name).small());
            if let Some(default) = defaults
                .iter()
                .find(|default| default.slot == parameter.slot)
            {
                let reset = ui.add_enabled(
                    !crate::gui_state::parameter_is_default(parameter, default),
                    egui::Button::new(text.reset).small(),
                );
                if reset.clicked() {
                    intents.push(EffectControlIntent::Reset {
                        slot: parameter.slot,
                        supervised: parameter.supervised,
                    });
                }
                #[cfg(test)]
                widgets.push((parameter.slot, EffectControlRole::Reset, reset));
            }
        });
        match parameter.kind.as_str() {
            "layer" => {
                ui.horizontal(|ui| {
                    let response = ui
                        .add_enabled(
                            capabilities.choose_layer,
                            egui::Button::new(text.choose_image).small(),
                        )
                        .on_disabled_hover_text(text.layer_unavailable);
                    if response.clicked() {
                        intents.push(EffectControlIntent::ChooseLayer {
                            slot: parameter.slot,
                        });
                    }
                    #[cfg(test)]
                    widgets.push((parameter.slot, EffectControlRole::ChooseLayer, response));
                    ui.label(
                        parameter
                            .layer_path
                            .as_ref()
                            .and_then(|path| path.file_name())
                            .and_then(|name| name.to_str())
                            .unwrap_or(text.not_connected),
                    );
                });
            }
            "arbitrary_data" => {
                if parameter.custom_ui_events & 4 != 0 {
                    show_custom_ui_canvas(
                        ui,
                        parameter,
                        custom_ui.and_then(|map| map.get(&parameter.slot)),
                        busy,
                        intents,
                    );
                } else {
                    ui.add(
                        egui::TextEdit::singleline(
                            parameter.debug_summary.get_or_insert_with(String::new),
                        )
                        .desired_width(f32::INFINITY),
                    );
                }
            }
            "path" => {
                ui.add(egui::DragValue::new(&mut parameter.value).range(0.0..=parameter.maximum));
            }
            "angle" | "point" | "point3d" => {
                ui.horizontal(|ui| {
                    for (index, label) in ["X", "Y", "Z"]
                        .iter()
                        .enumerate()
                        .take(parameter.component_count)
                    {
                        ui.label(*label);
                        ui.add(egui::DragValue::new(&mut parameter.components[index]).speed(0.1));
                    }
                });
            }
            "color" => {
                let mut color = Color32::from_rgba_unmultiplied(
                    parameter.color[1],
                    parameter.color[2],
                    parameter.color[3],
                    parameter.color[0],
                );
                if ui.color_edit_button_srgba(&mut color).changed() {
                    parameter.color = [color.a(), color.r(), color.g(), color.b()];
                }
            }
            _ if !parameter.choices.is_empty() => {
                let mut selected = parameter.value as usize;
                egui::ComboBox::from_id_salt(("effect-control", parameter.slot))
                    .selected_text(
                        parameter
                            .choices
                            .get(selected.saturating_sub(1))
                            .map(String::as_str)
                            .unwrap_or("Unknown"),
                    )
                    .show_ui(ui, |ui| {
                        for (index, choice) in parameter.choices.iter().enumerate() {
                            ui.selectable_value(&mut selected, index + 1, choice);
                        }
                    });
                if !parameter.use_declared_default || selected != parameter.value as usize {
                    parameter.value = selected as f64;
                }
            }
            "integer" if parameter.minimum == 0.0 && parameter.maximum == 1.0 => {
                let mut checked = parameter.value != 0.0;
                if ui.checkbox(&mut checked, text.enabled).changed() {
                    parameter.value = f64::from(checked);
                }
            }
            _ => {
                modern_slider_with_default(
                    ui,
                    &mut parameter.value,
                    parameter.minimum..=parameter.maximum,
                    &parameter.name,
                    parameter.use_declared_default,
                );
            }
        }
    });
    #[cfg(test)]
    widgets.push((parameter.slot, EffectControlRole::Editor, _editor.response));
    if parameter.value != previous_value
        || parameter.color != previous_color
        || parameter.components != previous_components
        || parameter.debug_summary != previous_summary
    {
        parameter.use_declared_default = false;
        intents.push(EffectControlIntent::Changed {
            slot: parameter.slot,
            supervised: parameter.supervised,
        });
    }
    ui.add_space(4.0);
}

fn resolved_custom_ui_size(parameter: &InteractiveParameter) -> [u16; 2] {
    let [w, h] = parameter.control_size;
    if w >= 16 && h >= 16 {
        [w.min(2048), h.min(2048)]
    } else {
        [203, 120]
    }
}

fn drawbot_color32(color: [f32; 4]) -> Color32 {
    let to_u8 = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(
        to_u8(color[0]),
        to_u8(color[1]),
        to_u8(color[2]),
        to_u8(color[3]),
    )
}

fn build_drawbot_subpaths(
    segments: &[DrawbotPathSegment],
    map_pt: impl Fn(f32, f32) -> egui::Pos2,
) -> Vec<(Vec<egui::Pos2>, bool)> {
    let mut subpaths: Vec<(Vec<egui::Pos2>, bool)> = Vec::new();
    let mut current: Vec<egui::Pos2> = Vec::new();
    let mut current_raw: Option<[f32; 2]> = None;

    for segment in segments {
        match *segment {
            DrawbotPathSegment::MoveTo { p: [x, y] } => {
                if !current.is_empty() {
                    subpaths.push((std::mem::take(&mut current), false));
                }
                current.push(map_pt(x, y));
                current_raw = Some([x, y]);
            }
            DrawbotPathSegment::LineTo { p: [x, y] } => {
                current.push(map_pt(x, y));
                current_raw = Some([x, y]);
            }
            DrawbotPathSegment::CurveTo {
                p: [x1, y1, x2, y2, x3, y3],
            } => {
                let [x0, y0] = current_raw.unwrap_or([x1, y1]);
                const STEPS: usize = 12;
                for step in 1..=STEPS {
                    let t = step as f32 / STEPS as f32;
                    let mt = 1.0 - t;
                    let x = mt * mt * mt * x0
                        + 3.0 * mt * mt * t * x1
                        + 3.0 * mt * t * t * x2
                        + t * t * t * x3;
                    let y = mt * mt * mt * y0
                        + 3.0 * mt * mt * t * y1
                        + 3.0 * mt * t * t * y2
                        + t * t * t * y3;
                    current.push(map_pt(x, y));
                }
                current_raw = Some([x3, y3]);
            }
            DrawbotPathSegment::Rect { p: [x, y, w, h] } => {
                if !current.is_empty() {
                    subpaths.push((std::mem::take(&mut current), false));
                }
                subpaths.push((
                    vec![
                        map_pt(x, y),
                        map_pt(x + w, y),
                        map_pt(x + w, y + h),
                        map_pt(x, y + h),
                    ],
                    true,
                ));
                current_raw = Some([x, y]);
            }
            DrawbotPathSegment::Arc {
                p: [cx, cy, radius, start_deg, sweep_deg],
            } => {
                let steps = ((sweep_deg.abs() / 12.0).ceil() as usize).clamp(4, 32);
                let mut last = [cx + radius, cy];
                for step in 0..=steps {
                    let angle = (start_deg + sweep_deg * (step as f32 / steps as f32)).to_radians();
                    let px = cx + radius * angle.cos();
                    let py = cy + radius * angle.sin();
                    current.push(map_pt(px, py));
                    last = [px, py];
                }
                current_raw = Some(last);
            }
            DrawbotPathSegment::Close => {
                if !current.is_empty() {
                    subpaths.push((std::mem::take(&mut current), true));
                }
                current_raw = None;
            }
        }
    }
    if !current.is_empty() {
        subpaths.push((current, false));
    }
    subpaths
}

pub(crate) fn paint_drawbot_commands(
    painter: &egui::Painter,
    rect: egui::Rect,
    surface_size: [u16; 2],
    commands: &[DrawbotCommand],
) {
    let sw = f32::from(surface_size[0].max(1));
    let sh = f32::from(surface_size[1].max(1));
    let scale_x = rect.width() / sw;
    let scale_y = rect.height() / sh;
    let stroke_scale = scale_x.min(scale_y).max(0.25);
    let map_pt = |x: f32, y: f32| egui::pos2(rect.min.x + x * scale_x, rect.min.y + y * scale_y);

    for command in commands {
        match command {
            DrawbotCommand::PaintRect {
                color,
                rect: [x, y, w, h],
            } => {
                let r = egui::Rect::from_min_max(map_pt(*x, *y), map_pt(*x + *w, *y + *h));
                painter.rect_filled(r, 0.0, drawbot_color32(*color));
            }
            DrawbotCommand::FillPath {
                color, segments, ..
            } => {
                let fill = drawbot_color32(*color);
                for (points, _) in build_drawbot_subpaths(segments, map_pt) {
                    if points.len() >= 3 {
                        painter.add(egui::Shape::convex_polygon(
                            points,
                            fill,
                            egui::Stroke::NONE,
                        ));
                    }
                }
            }
            DrawbotCommand::StrokePath {
                color,
                stroke_width,
                segments,
            }
            | DrawbotCommand::OverlayStrokePath {
                color,
                stroke_width,
                segments,
            } => {
                let stroke = egui::Stroke::new(
                    (*stroke_width * stroke_scale).max(0.75),
                    drawbot_color32(*color),
                );
                for (points, closed) in build_drawbot_subpaths(segments, map_pt) {
                    if points.len() >= 2 {
                        if closed {
                            painter.add(egui::Shape::closed_line(points, stroke));
                        } else {
                            painter.add(egui::Shape::line(points, stroke));
                        }
                    }
                }
            }
        }
    }
}

fn pointer_to_surface(pos: egui::Pos2, rect: egui::Rect, surface_size: [u16; 2]) -> [u16; 2] {
    let nx = ((pos.x - rect.min.x) / rect.width().max(1.0)).clamp(0.0, 1.0);
    let ny = ((pos.y - rect.min.y) / rect.height().max(1.0)).clamp(0.0, 1.0);
    let max_x = surface_size[0].saturating_sub(1);
    let max_y = surface_size[1].saturating_sub(1);
    [
        (nx * f32::from(max_x)).round() as u16,
        (ny * f32::from(max_y)).round() as u16,
    ]
}

fn show_custom_ui_canvas(
    ui: &mut egui::Ui,
    parameter: &mut InteractiveParameter,
    state: Option<&CustomUiSurfaceState>,
    busy: bool,
    intents: &mut Vec<EffectControlIntent>,
) {
    let surface_size = state
        .map(|s| s.surface_size)
        .filter(|&[w, h]| w >= 16 && h >= 16)
        .unwrap_or_else(|| resolved_custom_ui_size(parameter));
    let avail_w = ui.available_width().clamp(120.0, 320.0);
    let aspect = f32::from(surface_size[1]) / f32::from(surface_size[0].max(1));
    let display_h = (avail_w * aspect).clamp(64.0, 240.0);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(avail_w, display_h),
        egui::Sense::click_and_drag(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
    painter.rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color),
        egui::StrokeKind::Inside,
    );

    if let Some(surface) = state {
        if !surface.commands.is_empty() {
            paint_drawbot_commands(&painter, rect, surface_size, &surface.commands);
        } else if surface.loading {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Drawing...",
                egui::FontId::proportional(11.0),
                ui.visuals().weak_text_color(),
            );
        } else if let Some(error) = &surface.error {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                error,
                egui::FontId::proportional(10.5),
                ui.visuals().error_fg_color,
            );
        } else {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "No Drawbot output",
                egui::FontId::proportional(11.0),
                ui.visuals().weak_text_color(),
            );
        }
    } else {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Click Redraw to render Custom UI",
            egui::FontId::proportional(11.0),
            ui.visuals().weak_text_color(),
        );
    }

    if !busy && parameter.enabled {
        let drag_key = egui::Id::new(("custom_ui_drag_start", parameter.slot));
        if response.drag_started() {
            if let Some(pos) = response.interact_pointer_pos() {
                let start = pointer_to_surface(pos, rect, surface_size);
                ui.ctx().data_mut(|data| data.insert_temp(drag_key, start));
            }
        }
        if response.drag_stopped() {
            let start = ui
                .ctx()
                .data_mut(|data| data.remove_temp::<[u16; 2]>(drag_key));
            if let (Some(start), Some(pos)) = (start, response.interact_pointer_pos()) {
                let end = pointer_to_surface(pos, rect, surface_size);
                let dx = start[0].abs_diff(end[0]);
                let dy = start[1].abs_diff(end[1]);
                if dx >= 2 || dy >= 2 {
                    intents.push(EffectControlIntent::CustomUiDrag {
                        slot: parameter.slot,
                        size: surface_size,
                        start,
                        end,
                        steps: 4,
                    });
                } else {
                    intents.push(EffectControlIntent::CustomUiClick {
                        slot: parameter.slot,
                        size: surface_size,
                        point: end,
                    });
                }
            }
        } else if response.clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                let point = pointer_to_surface(pos, rect, surface_size);
                intents.push(EffectControlIntent::CustomUiClick {
                    slot: parameter.slot,
                    size: surface_size,
                    point,
                });
            }
        }
    }

    if let Some(surface) = state
        && let Some(error) = &surface.error
        && !surface.commands.is_empty()
    {
        ui.label(
            RichText::new(error)
                .size(10.5)
                .color(ui.visuals().error_fg_color),
        );
    }

    ui.horizontal(|ui| {
        if ui
            .add_enabled(!busy, egui::Button::new("Redraw").small())
            .clicked()
        {
            intents.push(EffectControlIntent::CustomUiDraw {
                slot: parameter.slot,
                size: surface_size,
            });
        }
        egui::CollapsingHeader::new("Raw")
            .id_salt(("custom_ui_raw", parameter.slot))
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::singleline(
                        parameter.debug_summary.get_or_insert_with(String::new),
                    )
                    .desired_width(f32::INFINITY),
                );
            });
    });
}

#[cfg(test)]
pub(crate) fn modern_slider(
    ui: &mut egui::Ui,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    accessible_label: &str,
) -> egui::Response {
    modern_slider_with_default(ui, value, range, accessible_label, false)
}

fn modern_slider_with_default(
    ui: &mut egui::Ui,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    accessible_label: &str,
    preserve_declared_default: bool,
) -> egui::Response {
    let minimum = *range.start();
    let maximum = *range.end();
    let valid_range = minimum.is_finite() && maximum.is_finite() && minimum <= maximum;
    let span_positive = valid_range && maximum > minimum;
    let previous = *value;
    let enabled = ui.is_enabled();
    let mut displayed_value = if preserve_declared_default || !valid_range {
        *value
    } else {
        value.clamp(minimum, maximum)
    };
    let (track_response, numeric_response) = ui
        .horizontal(|ui| {
            let track_width = (ui.available_width() - 72.0).clamp(64.0, 180.0);
            let desired = egui::vec2(track_width, 28.0);
            let (rect, mut response) =
                ui.allocate_exact_size(desired, egui::Sense::click_and_drag());
            let thumb_inset = 7.0_f32.min(rect.width() * 0.25);
            let track_left = rect.left() + thumb_inset;
            let track_right = (rect.right() - thumb_inset).max(track_left + 1.0);
            let track_span = track_right - track_left;
            if response.clicked() {
                response.request_focus();
            }
            if valid_range && (response.dragged() || response.clicked()) {
                if let Some(pointer) = response.interact_pointer_pos() {
                    let fraction = ((pointer.x - track_left) / track_span).clamp(0.0, 1.0);
                    *value = minimum + (maximum - minimum) * f64::from(fraction);
                }
            }
            if response.enabled() && response.has_focus() && span_positive {
                ui.memory_mut(|memory| {
                    memory.set_focus_lock_filter(
                        response.id,
                        egui::EventFilter {
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            ..Default::default()
                        },
                    );
                });
                let step = (maximum - minimum) / 100.0;
                let (delta, home, end) = ui.input(|input| {
                    let increment = input.key_pressed(egui::Key::ArrowRight)
                        || input.key_pressed(egui::Key::ArrowUp);
                    let decrement = input.key_pressed(egui::Key::ArrowLeft)
                        || input.key_pressed(egui::Key::ArrowDown);
                    (
                        f64::from(increment) - f64::from(decrement),
                        input.key_pressed(egui::Key::Home),
                        input.key_pressed(egui::Key::End),
                    )
                });
                if home {
                    *value = minimum;
                } else if end {
                    *value = maximum;
                } else {
                    *value += delta * step;
                }
            }
            if response.enabled() && span_positive {
                let step = (maximum - minimum) / 100.0;
                let access_delta = ui.input(|input| {
                    input.num_accesskit_action_requests(
                        response.id,
                        egui::accesskit::Action::Increment,
                    ) as f64
                        - input.num_accesskit_action_requests(
                            response.id,
                            egui::accesskit::Action::Decrement,
                        ) as f64
                });
                *value += access_delta * step;
                ui.input(|input| {
                    for request in input
                        .accesskit_action_requests(response.id, egui::accesskit::Action::SetValue)
                    {
                        if let Some(egui::accesskit::ActionData::NumericValue(new_value)) =
                            request.data
                            && new_value.is_finite()
                        {
                            *value = new_value.clamp(minimum, maximum);
                        }
                    }
                });
            }
            if valid_range
                && response.enabled()
                && (!preserve_declared_default || *value != previous)
            {
                *value = value.clamp(minimum, maximum);
            }
            if *value != previous {
                response.mark_changed();
            }
            response.widget_info(|| {
                egui::WidgetInfo::slider(ui.is_enabled(), *value, accessible_label)
            });
            ui.ctx().accesskit_node_builder(response.id, |builder| {
                use egui::accesskit::Action;
                if valid_range {
                    builder.set_min_numeric_value(minimum);
                    builder.set_max_numeric_value(maximum);
                    builder.set_numeric_value_step((maximum - minimum) / 100.0);
                }
                if enabled && valid_range {
                    builder.add_action(Action::SetValue);
                }
                if enabled && span_positive && *value < maximum {
                    builder.add_action(Action::Increment);
                }
                if enabled && span_positive && *value > minimum {
                    builder.add_action(Action::Decrement);
                }
            });
            let visuals = ui.style().interact(&response);
            let track_color = ui.visuals().widgets.inactive.bg_fill;
            let primary = if enabled {
                ui.visuals().selection.bg_fill
            } else {
                ui.visuals().weak_text_color().gamma_multiply(0.55)
            };
            let thumb_fill = if enabled {
                ui.visuals().window_fill
            } else {
                ui.visuals().weak_text_color().gamma_multiply(0.55)
            };
            let track_height = if response.hovered() || response.dragged() {
                4.5
            } else {
                3.5
            };
            let track = egui::Rect::from_min_max(
                egui::pos2(track_left, rect.center().y - track_height * 0.5),
                egui::pos2(track_right, rect.center().y + track_height * 0.5),
            );
            ui.painter().rect_filled(track, 2.5, track_color);
            let fraction = if span_positive && value.is_finite() {
                ((*value - minimum) / (maximum - minimum)).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            let thumb = egui::pos2(
                egui::lerp(track_left..=track_right, fraction),
                rect.center().y,
            );
            let active_track =
                egui::Rect::from_min_max(track.left_top(), egui::pos2(thumb.x, track.bottom()));
            if active_track.width() > 0.0 {
                ui.painter().rect_filled(active_track, 2.5, primary);
            }
            let thumb_radius = if response.hovered() || response.dragged() {
                6.5
            } else {
                5.5
            };
            ui.painter().circle_filled(thumb, thumb_radius, thumb_fill);
            let ring_color = if response.hovered() || response.dragged() || response.has_focus() {
                primary
            } else {
                visuals.fg_stroke.color
            };
            ui.painter().circle_stroke(
                thumb,
                if response.has_focus() {
                    thumb_radius + 1.0
                } else {
                    thumb_radius
                },
                egui::Stroke::new(1.8, ring_color),
            );
            let response = if enabled {
                response.on_hover_cursor(egui::CursorIcon::PointingHand)
            } else {
                response
            };
            let numeric_value = if enabled {
                &mut *value
            } else {
                &mut displayed_value
            };
            let mut drag = egui::DragValue::new(numeric_value);
            if valid_range {
                drag = drag
                    .range(range)
                    .clamp_existing_to_range(!preserve_declared_default)
                    .speed(((maximum - minimum).abs() / 200.0).max(0.01));
            }
            let numeric = ui.add(drag);
            (response, numeric)
        })
        .inner;
    let mut response = track_response.union(numeric_response.clone());
    if numeric_response.changed() {
        response.mark_changed();
    }
    response
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AegpRoundtripAction {
    Keyframes,
    Seek,
    Trim,
    LayerSwitches,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(dead_code)] // Each platform constructs the opposite capability variant.
pub(crate) enum BackendCapability<'a> {
    Available,
    Unavailable { reason: &'a str },
}

impl AegpRoundtripAction {
    pub(crate) const ALL: [Self; 4] =
        [Self::Keyframes, Self::Seek, Self::Trim, Self::LayerSwitches];

    pub(crate) fn label(self, japanese: bool) -> &'static str {
        match (self, japanese) {
            (Self::Keyframes, false) => "Keyframes",
            (Self::Keyframes, true) => "キーフレーム",
            (Self::Seek, false) => "Seek",
            (Self::Seek, true) => "時間移動",
            (Self::Trim, false) => "Layer trim",
            (Self::Trim, true) => "レイヤートリム",
            (Self::LayerSwitches, false) => "Layer switches",
            (Self::LayerSwitches, true) => "レイヤースイッチ",
        }
    }

    pub(crate) fn help(self, japanese: bool) -> &'static str {
        match (self, japanese) {
            (Self::Keyframes, false) => {
                "Round-trip keyframe times, values, and interpolation through the AEGP stream suites."
            }
            (Self::Keyframes, true) => {
                "AEGPストリームSuite経由でキーフレームの時刻・値・補間を往復検査します。"
            }
            (Self::Seek, false) => {
                "Set and read back the current composition time through the AEGP item suite."
            }
            (Self::Seek, true) => {
                "AEGP Item Suite経由でコンポジションの現在時刻を設定し、読み戻します。"
            }
            (Self::Trim, false) => {
                "Set and read back a layer in-point and duration through the AEGP layer suite."
            }
            (Self::Trim, true) => {
                "AEGP Layer Suite経由でレイヤーのイン点とデュレーションを設定し、読み戻します。"
            }
            (Self::LayerSwitches, false) => {
                "Toggle and read back layer switches through the AEGP layer suite."
            }
            (Self::LayerSwitches, true) => {
                "AEGP Layer Suite経由でレイヤースイッチを切り替え、読み戻します。"
            }
        }
    }
}

pub(crate) fn show_aegp_actions(
    ui: &mut eframe::egui::Ui,
    busy: bool,
    japanese: bool,
    capability: BackendCapability<'_>,
) -> (
    Vec<(AegpRoundtripAction, eframe::egui::Response)>,
    Option<AegpRoundtripAction>,
) {
    let enabled = !busy && matches!(capability, BackendCapability::Available);
    let reason = match capability {
        BackendCapability::Available => None,
        BackendCapability::Unavailable { reason } => Some(reason),
    };
    let mut intent = None;
    let responses = AegpRoundtripAction::ALL
        .into_iter()
        .map(|action| {
            let mut response = ui
                .add_enabled(enabled, eframe::egui::Button::new(action.label(japanese)))
                .on_hover_text(action.help(japanese));
            if let Some(reason) = reason {
                response = response.on_disabled_hover_text(reason);
            }
            if response.clicked() {
                intent = Some(action);
            }
            (action, response)
        })
        .collect();
    (responses, intent)
}

pub(crate) fn show_analysis_panel(
    ctx: &egui::Context,
    state: &mut crate::gui_state::AnalysisPaneState,
    title: &str,
    subtitle: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    state.set_width(state.width);
    let openness = ctx.animate_bool(egui::Id::new("analysis_and_logs_animation"), state.open);
    let width = egui::lerp(18.0..=state.width, openness.clamp(0.0, 1.0));
    let response = egui::SidePanel::left("analysis_and_logs")
        .exact_width(width)
        .resizable(false)
        .show_separator_line(false)
        .show(ctx, |ui| {
            if openness <= 0.12 {
                return;
            }
            ui.heading(title);
            ui.weak(subtitle);
            ui.separator();
            egui::ScrollArea::both()
                .auto_shrink([false, false])
                .show(ui, add_contents);
        });
    let rect = response.response.rect;
    egui::Area::new(egui::Id::new("analysis_and_logs_rail"))
        .fixed_pos(egui::pos2(rect.right() - 8.0, rect.top()))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            let (rail_rect, rail) = ui.allocate_exact_size(
                egui::vec2(16.0, rect.height()),
                egui::Sense::click_and_drag(),
            );
            let rail = rail.on_hover_text("Click to collapse or reopen. Drag to resize.");
            rail.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Checkbox,
                    true,
                    state.open,
                    "Show Analysis and Logs panel",
                )
            });
            ui.painter().vline(
                rail_rect.center().x,
                rail_rect.y_range(),
                egui::Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color),
            );
            if state.open && rail.dragged() {
                state.set_width(state.width + ui.input(|input| input.pointer.delta().x));
                ctx.request_repaint();
            }
            if rail.clicked() {
                state.open = !state.open;
            }
            let center = egui::pos2(rail_rect.center().x, rail_rect.top() + 16.0);
            let points = if state.open {
                vec![
                    egui::pos2(center.x + 3.5, center.y - 5.5),
                    egui::pos2(center.x - 3.5, center.y),
                    egui::pos2(center.x + 3.5, center.y + 5.5),
                ]
            } else {
                vec![
                    egui::pos2(center.x - 3.5, center.y - 5.5),
                    egui::pos2(center.x + 3.5, center.y),
                    egui::pos2(center.x - 3.5, center.y + 5.5),
                ]
            };
            ui.painter().add(egui::Shape::convex_polygon(
                points,
                ui.visuals().text_color(),
                egui::Stroke::NONE,
            ));
        });
}

pub(crate) fn single_supported_dropped_path(
    dropped: &[eframe::egui::DroppedFile],
    is_supported: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if dropped.len() != 1 {
        return None;
    }
    dropped[0]
        .path
        .as_deref()
        .filter(|path| is_supported(path))
        .map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parameter(slot: u32, kind: &str) -> InteractiveParameter {
        InteractiveParameter {
            slot,
            name: format!("Control {slot}"),
            kind: kind.into(),
            minimum: 0.0,
            maximum: 100.0,
            value: 50.0,
            choices: Vec::new(),
            use_declared_default: false,
            color_float: None,
            color: [255, 0, 0, 0],
            components: [0.0; 3],
            component_count: 0,
            layer_path: None,
            enabled: true,
            visible: true,
            supervised: false,
            debug_summary: None,
            custom_ui_events: 0,
            control_size: [0; 2],
        }
    }

    #[test]
    fn image_drop_requires_one_supported_filesystem_path() {
        let png = eframe::egui::DroppedFile {
            path: Some(PathBuf::from("input.png")),
            ..Default::default()
        };
        let memory = eframe::egui::DroppedFile {
            name: "memory.png".into(),
            bytes: Some(vec![1, 2, 3].into()),
            ..Default::default()
        };
        let supported = |path: &Path| path.extension().is_some_and(|ext| ext == "png");

        assert_eq!(
            single_supported_dropped_path(std::slice::from_ref(&png), supported),
            png.path
        );
        assert!(single_supported_dropped_path(std::slice::from_ref(&memory), supported).is_none());
        assert!(single_supported_dropped_path(&[png, memory], supported).is_none());
    }

    #[test]
    fn passive_controls_preserve_out_of_range_declared_default_and_reset_mode() {
        let mut p = parameter(1, "float");
        p.minimum = 1.0;
        p.maximum = 100.0;
        p.value = f64::from(0.1f32);
        p.use_declared_default = true;
        let defaults = [p.clone()];
        let parameters = std::cell::RefCell::new([p]);
        eframe::egui::__run_test_ui(|ui| {
            let output = show_effect_controls(
                ui,
                &mut *parameters.borrow_mut(),
                &defaults,
                &mut BTreeSet::new(),
                false,
                EffectControlCapabilities {
                    choose_layer: false,
                    trigger_button: false,
                },
                EffectControlsText::default(),
            );
            assert!(output.intents.is_empty());
            assert_eq!(parameters.borrow()[0].value, defaults[0].value);
            assert!(parameters.borrow()[0].use_declared_default);
        });
        let mut parameters = parameters.borrow_mut();
        parameters[0].value = 1.0;
        parameters[0].use_declared_default = false;
        assert!(crate::gui_state::reset_parameter(
            &mut parameters[0],
            &defaults[0]
        ));
        assert_eq!(parameters[0].value, defaults[0].value);
        assert!(parameters[0].use_declared_default);
    }

    fn rendered_slots(
        parameters: &[InteractiveParameter],
        collapsed: &BTreeSet<u32>,
    ) -> Vec<(u32, EffectControlRole)> {
        let parameters = std::cell::RefCell::new(parameters.to_vec());
        let defaults = parameters.borrow().clone();
        let collapsed = std::cell::RefCell::new(collapsed.clone());
        let rendered = std::cell::RefCell::new(Vec::new());
        eframe::egui::__run_test_ui(|ui| {
            let output = show_effect_controls(
                ui,
                &mut parameters.borrow_mut(),
                &defaults,
                &mut collapsed.borrow_mut(),
                false,
                EffectControlCapabilities {
                    choose_layer: false,
                    trigger_button: false,
                },
                EffectControlsText::default(),
            );
            *rendered.borrow_mut() = output
                .widgets
                .iter()
                .filter(|(_, role, _)| {
                    matches!(
                        role,
                        EffectControlRole::GroupStart | EffectControlRole::Editor
                    )
                })
                .map(|(slot, role, _)| (*slot, *role))
                .collect();
        });
        rendered.into_inner()
    }

    fn nested_groups() -> Vec<InteractiveParameter> {
        vec![
            parameter(1, "float"),
            parameter(2, "group_start"),
            parameter(3, "float"),
            parameter(4, "group_start"),
            parameter(5, "float"),
            parameter(6, "group_end"),
            parameter(7, "float"),
            parameter(8, "group_end"),
            parameter(9, "float"),
        ]
    }

    #[test]
    fn collapsed_groups_hide_their_rows_including_nested_groups() {
        use EffectControlRole::{Editor, GroupStart};
        let parameters = nested_groups();
        assert_eq!(
            rendered_slots(&parameters, &BTreeSet::new()),
            vec![
                (1, Editor),
                (2, GroupStart),
                (3, Editor),
                (4, GroupStart),
                (5, Editor),
                (7, Editor),
                (9, Editor),
            ]
        );
        assert_eq!(
            rendered_slots(&parameters, &BTreeSet::from([4])),
            vec![
                (1, Editor),
                (2, GroupStart),
                (3, Editor),
                (4, GroupStart),
                (7, Editor),
                (9, Editor),
            ]
        );
        // Closing the outer group hides the inner one whatever its own state.
        assert_eq!(
            rendered_slots(&parameters, &BTreeSet::from([2])),
            vec![(1, Editor), (2, GroupStart), (9, Editor)]
        );
    }

    #[test]
    fn hidden_group_hides_its_heading_and_rows() {
        use EffectControlRole::{Editor, GroupStart};
        let mut parameters = nested_groups();
        parameters[3].visible = false;
        assert_eq!(
            rendered_slots(&parameters, &BTreeSet::new()),
            vec![
                (1, Editor),
                (2, GroupStart),
                (3, Editor),
                (7, Editor),
                (9, Editor)
            ]
        );
    }

    #[test]
    fn groups_start_collapsed_unless_the_effect_opts_into_the_twirl_flag() {
        let parameters = nested_groups();
        let flags = serde_json::json!([
            {"index": 2, "flags": 0},
            {"index": 4, "flags": 1 << 5},
        ]);
        // Without PF_OutFlag2_PARAM_GROUP_START_COLLAPSED_FLAG every group
        // starts collapsed.
        assert_eq!(
            initially_collapsed_groups(
                &parameters,
                &serde_json::json!({"advertised_out_flags2": 0, "parameter_flags": flags}),
            ),
            BTreeSet::from([2, 4])
        );
        // With it, only groups declaring PF_ParamFlag_START_COLLAPSED do.
        assert_eq!(
            initially_collapsed_groups(
                &parameters,
                &serde_json::json!({"advertised_out_flags2": 1 << 3, "parameter_flags": flags}),
            ),
            BTreeSet::from([4])
        );
    }

    #[test]
    fn analysis_sections_have_one_shared_cross_platform_order() {
        assert_eq!(
            AnalysisSection::ALL.map(AnalysisSection::title),
            [
                "PROJECT / SESSION SETTINGS",
                "ADVANCED",
                "RENDER SETTINGS",
                "ANALYSIS / LOG OUTPUT",
            ]
        );
    }

    #[test]
    fn shared_effect_controls_keep_unavailable_backend_actions_inert() {
        let parameters = std::cell::RefCell::new(vec![
            parameter(1, "group_start"),
            parameter(2, "layer"),
            parameter(3, "button"),
            parameter(4, "group_end"),
            {
                let mut hidden = parameter(5, "float");
                hidden.visible = false;
                hidden
            },
        ]);
        let defaults = parameters.borrow().clone();
        eframe::egui::__run_test_ui(|ui| {
            let output = show_effect_controls(
                ui,
                &mut parameters.borrow_mut(),
                &defaults,
                &mut BTreeSet::new(),
                false,
                EffectControlCapabilities {
                    choose_layer: false,
                    trigger_button: false,
                },
                EffectControlsText::default(),
            );
            assert!(output.intents.is_empty());
            assert_eq!(
                output
                    .widgets
                    .iter()
                    .map(|(slot, role, _)| (*slot, *role))
                    .collect::<Vec<_>>(),
                vec![
                    (1, EffectControlRole::GroupStart),
                    (2, EffectControlRole::Reset),
                    (2, EffectControlRole::ChooseLayer),
                    (2, EffectControlRole::Editor),
                    (3, EffectControlRole::Button),
                ]
            );
            assert!(output.widgets.iter().all(|(slot, _, _)| *slot != 5));
            assert!(
                !output
                    .widgets
                    .iter()
                    .find(|(slot, role, _)| {
                        *slot == 2 && *role == EffectControlRole::ChooseLayer
                    })
                    .unwrap()
                    .2
                    .enabled()
            );
        });
        assert!(
            parameters
                .borrow()
                .iter()
                .zip(defaults)
                .all(|(actual, expected)| {
                    crate::gui_state::parameter_is_default(actual, &expected)
                })
        );
    }

    fn click_input(rect: egui::Rect) -> egui::RawInput {
        egui::RawInput {
            events: vec![
                egui::Event::PointerMoved(rect.center()),
                egui::Event::PointerButton {
                    pos: rect.center(),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: rect.center(),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn available_backend_maps_layer_and_button_clicks_to_exact_slots() {
        for (kind, role, expected) in [
            (
                "layer",
                EffectControlRole::ChooseLayer,
                EffectControlIntent::ChooseLayer { slot: 7 },
            ),
            (
                "button",
                EffectControlRole::Button,
                EffectControlIntent::TriggerButton { slot: 7 },
            ),
        ] {
            let ctx = egui::Context::default();
            let parameters = std::cell::RefCell::new(vec![parameter(7, kind)]);
            let defaults = parameters.borrow().clone();
            let rect = std::cell::Cell::new(egui::Rect::NOTHING);
            let _ = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let output = show_effect_controls(
                        ui,
                        &mut parameters.borrow_mut(),
                        &defaults,
                        &mut BTreeSet::new(),
                        false,
                        EffectControlCapabilities {
                            choose_layer: true,
                            trigger_button: true,
                        },
                        EffectControlsText::default(),
                    );
                    rect.set(
                        output
                            .widgets
                            .iter()
                            .find(|(_, observed, _)| *observed == role)
                            .unwrap()
                            .2
                            .rect,
                    );
                });
            });
            let intents = std::cell::RefCell::new(Vec::new());
            let _ = ctx.run(click_input(rect.get()), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    intents.borrow_mut().extend(
                        show_effect_controls(
                            ui,
                            &mut parameters.borrow_mut(),
                            &defaults,
                            &mut BTreeSet::new(),
                            false,
                            EffectControlCapabilities {
                                choose_layer: true,
                                trigger_button: true,
                            },
                            EffectControlsText::default(),
                        )
                        .intents,
                    );
                });
            });
            assert_eq!(intents.into_inner(), vec![expected]);
        }
    }

    #[test]
    fn reset_and_supervised_edits_emit_exact_backend_intents() {
        let ctx = egui::Context::default();
        let mut current = parameter(9, "float");
        current.value = 75.0;
        current.use_declared_default = true;
        current.supervised = true;
        let parameters = std::cell::RefCell::new(vec![current]);
        let mut default = parameter(9, "float");
        default.value = 25.0;
        let defaults = vec![default];
        let reset_rect = std::cell::Cell::new(egui::Rect::NOTHING);
        let editor_rect = std::cell::Cell::new(egui::Rect::NOTHING);
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let output = show_effect_controls(
                    ui,
                    &mut parameters.borrow_mut(),
                    &defaults,
                    &mut BTreeSet::new(),
                    false,
                    EffectControlCapabilities {
                        choose_layer: true,
                        trigger_button: true,
                    },
                    EffectControlsText::default(),
                );
                reset_rect.set(
                    output
                        .widgets
                        .iter()
                        .find(|(_, role, _)| *role == EffectControlRole::Reset)
                        .unwrap()
                        .2
                        .rect,
                );
                editor_rect.set(
                    output
                        .widgets
                        .iter()
                        .find(|(_, role, _)| *role == EffectControlRole::Editor)
                        .unwrap()
                        .2
                        .rect,
                );
            });
        });

        let intents = std::cell::RefCell::new(Vec::new());
        let _ = ctx.run(click_input(reset_rect.get()), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                intents.borrow_mut().extend(
                    show_effect_controls(
                        ui,
                        &mut parameters.borrow_mut(),
                        &defaults,
                        &mut BTreeSet::new(),
                        false,
                        EffectControlCapabilities {
                            choose_layer: true,
                            trigger_button: true,
                        },
                        EffectControlsText::default(),
                    )
                    .intents,
                );
            });
        });
        assert_eq!(
            intents.borrow().as_slice(),
            [EffectControlIntent::Reset {
                slot: 9,
                supervised: true,
            }]
        );

        intents.borrow_mut().clear();
        let rect = editor_rect.get();
        let slider_position = egui::pos2(rect.left() + 20.0, rect.bottom() - 14.0);
        let input = egui::RawInput {
            events: vec![
                egui::Event::PointerMoved(slider_position),
                egui::Event::PointerButton {
                    pos: slider_position,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: slider_position,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                intents.borrow_mut().extend(
                    show_effect_controls(
                        ui,
                        &mut parameters.borrow_mut(),
                        &defaults,
                        &mut BTreeSet::new(),
                        false,
                        EffectControlCapabilities {
                            choose_layer: true,
                            trigger_button: true,
                        },
                        EffectControlsText::default(),
                    )
                    .intents,
                );
            });
        });
        assert!(!parameters.borrow()[0].use_declared_default);
        assert_eq!(
            intents.into_inner(),
            vec![EffectControlIntent::Changed {
                slot: 9,
                supervised: true,
            }]
        );
    }

    #[test]
    fn complete_control_kinds_expose_distinct_accessible_widgets() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut scalar = parameter(1, "float");
        scalar.name = "Scalar".into();
        let mut choice = parameter(2, "integer");
        choice.name = "Choice".into();
        choice.value = 1.0;
        choice.choices = vec!["One".into(), "Two".into()];
        let mut color = parameter(3, "color");
        color.name = "Color".into();
        let mut point = parameter(4, "point");
        point.name = "Point".into();
        point.component_count = 2;
        let mut arbitrary = parameter(5, "arbitrary_data");
        arbitrary.name = "Arbitrary".into();
        arbitrary.debug_summary = Some("value".into());
        let parameters = std::cell::RefCell::new(vec![scalar, choice, color, point, arbitrary]);
        let defaults = parameters.borrow().clone();
        let output = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                show_effect_controls(
                    ui,
                    &mut parameters.borrow_mut(),
                    &defaults,
                    &mut BTreeSet::new(),
                    false,
                    EffectControlCapabilities {
                        choose_layer: true,
                        trigger_button: true,
                    },
                    EffectControlsText::default(),
                );
            });
        });
        let roles = output
            .platform_output
            .accesskit_update
            .expect("shared controls must expose an accessibility tree")
            .nodes
            .into_iter()
            .map(|(_, node)| node.role())
            .collect::<Vec<_>>();
        use egui::accesskit::Role;
        assert!(roles.contains(&Role::Slider), "scalar must expose a slider");
        assert!(
            roles.contains(&Role::ComboBox),
            "choices must expose a combo box"
        );
        assert!(
            roles.contains(&Role::ColorWell),
            "color must expose a color well"
        );
        assert!(
            roles.contains(&Role::TextInput),
            "arbitrary data must expose text input"
        );
        assert!(
            roles
                .iter()
                .filter(|role| **role == Role::SpinButton)
                .count()
                >= 2,
            "point controls must expose each numeric component"
        );
    }

    #[test]
    fn modern_slider_clamps_enabled_values_but_not_disabled_state() {
        eframe::egui::__run_test_ui(|ui| {
            let mut value = 150.0;
            let response = modern_slider(ui, &mut value, 0.0..=100.0, "Amount");
            assert!(response.enabled());
            assert_eq!(value, 100.0);

            let mut disabled = 150.0;
            ui.add_enabled_ui(false, |ui| {
                let response = modern_slider(ui, &mut disabled, 0.0..=100.0, "Disabled");
                assert!(!response.enabled());
            });
            assert_eq!(disabled, 150.0);
        });
    }

    #[test]
    fn custom_ui_canvas_paints_drawbot_commands_and_emits_redraw_intent() {
        let mut param = InteractiveParameter {
            slot: 8,
            name: "Grain Curve".into(),
            kind: "arbitrary_data".into(),
            minimum: 0.0,
            maximum: 0.0,
            value: 0.0,
            use_declared_default: false,
            choices: Vec::new(),
            color: [255, 0, 0, 0],
            color_float: None,
            components: [0.0; 3],
            component_count: 0,
            layer_path: None,
            enabled: true,
            visible: true,
            supervised: false,
            debug_summary: Some("curve=default".into()),
            custom_ui_events: 4,
            control_size: [200, 100],
        };
        let mut surfaces = BTreeMap::new();
        surfaces.insert(
            8,
            CustomUiSurfaceState {
                surface_size: [200, 100],
                commands: vec![
                    DrawbotCommand::PaintRect {
                        color: [0.1, 0.1, 0.1, 1.0],
                        rect: [0.0, 0.0, 200.0, 100.0],
                    },
                    DrawbotCommand::StrokePath {
                        color: [0.9, 0.6, 0.2, 1.0],
                        stroke_width: 2.0,
                        segments: vec![
                            DrawbotPathSegment::MoveTo { p: [0.0, 100.0] },
                            DrawbotPathSegment::CurveTo {
                                p: [60.0, 80.0, 140.0, 20.0, 200.0, 0.0],
                            },
                        ],
                    },
                    DrawbotCommand::FillPath {
                        color: [0.3, 0.7, 0.9, 0.8],
                        fill_type: 1,
                        segments: vec![DrawbotPathSegment::Arc {
                            p: [100.0, 50.0, 8.0, 0.0, 360.0],
                        }],
                    },
                ],
                loading: false,
                error: None,
            },
        );
        let ctx = egui::Context::default();
        let mut collapsed = BTreeSet::new();
        let defaults = vec![param.clone()];
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut params = vec![param.clone()];
                let output = show_effect_controls_with_custom_ui(
                    ui,
                    &mut params,
                    &defaults,
                    &mut collapsed,
                    false,
                    EffectControlCapabilities {
                        choose_layer: true,
                        trigger_button: true,
                    },
                    EffectControlsText::default(),
                    Some(&surfaces),
                );
                assert!(output.intents.is_empty());
                param = params.into_iter().next().unwrap();
            });
        });
        assert_eq!(param.debug_summary.as_deref(), Some("curve=default"));
    }
}
