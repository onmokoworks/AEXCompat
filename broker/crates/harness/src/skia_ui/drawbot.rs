use super::widgets::UiRect;
use aexcompat_broker::image_render::{DrawbotCommand, DrawbotPathSegment};
use skia_safe::{Canvas, Color, Paint, PaintStyle, Path, PathBuilder, PathFillType, Point, Rect};

fn color_from_drawbot(rgba: [f32; 4]) -> Color {
    let to_u8 = |v: f32| {
        if v.is_finite() {
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        } else {
            0
        }
    };
    Color::from_argb(
        to_u8(rgba[3]),
        to_u8(rgba[0]),
        to_u8(rgba[1]),
        to_u8(rgba[2]),
    )
}

fn build_drawbot_path(segments: &[DrawbotPathSegment], fill_type: PathFillType) -> Path {
    let mut builder = PathBuilder::new_path(&Path::default());
    builder.set_fill_type(fill_type);
    for segment in segments {
        match segment {
            DrawbotPathSegment::MoveTo { p } if p[0].is_finite() && p[1].is_finite() => {
                builder.move_to(Point::new(p[0], p[1]));
            }
            DrawbotPathSegment::LineTo { p } if p[0].is_finite() && p[1].is_finite() => {
                builder.line_to(Point::new(p[0], p[1]));
            }
            DrawbotPathSegment::CurveTo { p } if p.iter().all(|v| v.is_finite()) => {
                builder.cubic_to(
                    Point::new(p[0], p[1]),
                    Point::new(p[2], p[3]),
                    Point::new(p[4], p[5]),
                );
            }
            DrawbotPathSegment::Rect { p }
                if p.iter().all(|v| v.is_finite()) && p[2] >= 0.0 && p[3] >= 0.0 =>
            {
                builder.add_rect(Rect::from_xywh(p[0], p[1], p[2], p[3]), None, None);
            }
            DrawbotPathSegment::Arc { p } if p.iter().all(|v| v.is_finite()) && p[2] > 0.0 => {
                let (cx, cy, r, start_deg, sweep_deg) = (p[0], p[1], p[2], p[3], p[4]);
                let oval = Rect::from_xywh(cx - r, cy - r, r * 2.0, r * 2.0);
                builder.arc_to(oval, start_deg, sweep_deg, false);
            }
            DrawbotPathSegment::Close => {
                builder.close();
            }
            _ => {}
        }
    }
    builder.detach()
}

/// Renders recorded After Effects Drawbot commands natively through Skia with
/// anti-aliased paths, true cubic Beziers, arcs, and EvenOdd/Winding fill rules.
pub(crate) fn paint_drawbot_commands_skia(
    canvas: &Canvas,
    bounds: UiRect,
    surface_size: [u16; 2],
    commands: &[DrawbotCommand],
) {
    if bounds.w <= 0.0 || bounds.h <= 0.0 {
        return;
    }
    let src_w = f32::from(surface_size[0].max(1));
    let src_h = f32::from(surface_size[1].max(1));
    let scale_x = bounds.w / src_w;
    let scale_y = bounds.h / src_h;

    canvas.save();
    canvas.clip_rect(bounds.to_skia(), None, true);
    canvas.translate((bounds.x, bounds.y));
    canvas.scale((scale_x, scale_y));

    for command in commands {
        match command {
            DrawbotCommand::PaintRect { color, rect } => {
                if !rect.iter().all(|v| v.is_finite()) {
                    continue;
                }
                let mut paint = Paint::default();
                paint.set_anti_alias(true);
                paint.set_style(PaintStyle::Fill);
                paint.set_color(color_from_drawbot(*color));
                canvas.draw_rect(Rect::from_xywh(rect[0], rect[1], rect[2], rect[3]), &paint);
            }
            DrawbotCommand::FillPath {
                color,
                fill_type,
                segments,
            } => {
                let skia_fill = if *fill_type == 1 {
                    PathFillType::Winding
                } else {
                    PathFillType::EvenOdd
                };
                let path = build_drawbot_path(segments, skia_fill);
                let mut paint = Paint::default();
                paint.set_anti_alias(true);
                paint.set_style(PaintStyle::Fill);
                paint.set_color(color_from_drawbot(*color));
                canvas.draw_path(&path, &paint);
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
                let width = if stroke_width.is_finite() && *stroke_width > 0.0 {
                    *stroke_width
                } else {
                    1.0
                };
                let path = build_drawbot_path(segments, PathFillType::Winding);
                let mut paint = Paint::default();
                paint.set_anti_alias(true);
                paint.set_style(PaintStyle::Stroke);
                paint.set_stroke_width(width);
                paint.set_color(color_from_drawbot(*color));
                canvas.draw_path(&path, &paint);
            }
        }
    }

    canvas.restore();
}
