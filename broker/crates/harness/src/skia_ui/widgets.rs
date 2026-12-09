use super::theme::{SkiaTheme, SkiaTypography};
use skia_safe::{Canvas, Color, Paint, PaintStyle, Point, RRect, Rect};

/// Logical-pixel rectangle with layout helpers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct UiRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl UiRect {
    pub(crate) const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub(crate) fn right(self) -> f32 {
        self.x + self.w
    }

    pub(crate) fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub(crate) fn center_x(self) -> f32 {
        self.x + self.w * 0.5
    }

    pub(crate) fn center_y(self) -> f32 {
        self.y + self.h * 0.5
    }

    pub(crate) fn contains(self, px: f32, py: f32) -> bool {
        self.w > 0.0
            && self.h > 0.0
            && px >= self.x
            && px <= self.right()
            && py >= self.y
            && py <= self.bottom()
    }

    pub(crate) fn inset(self, dx: f32, dy: f32) -> Self {
        Self::new(
            self.x + dx,
            self.y + dy,
            (self.w - dx * 2.0).max(0.0),
            (self.h - dy * 2.0).max(0.0),
        )
    }

    pub(crate) fn split_top(self, height: f32) -> (Self, Self) {
        let avail = if self.h.is_finite() {
            self.h.max(0.0)
        } else {
            0.0
        };
        let clamped = if height.is_finite() {
            height.clamp(0.0, avail)
        } else {
            0.0
        };
        (
            Self::new(self.x, self.y, self.w, clamped),
            Self::new(self.x, self.y + clamped, self.w, (avail - clamped).max(0.0)),
        )
    }

    pub(crate) fn split_bottom(self, height: f32) -> (Self, Self) {
        let avail = if self.h.is_finite() {
            self.h.max(0.0)
        } else {
            0.0
        };
        let clamped = if height.is_finite() {
            height.clamp(0.0, avail)
        } else {
            0.0
        };
        let top_h = (avail - clamped).max(0.0);
        (
            Self::new(self.x, self.y, self.w, top_h),
            Self::new(self.x, self.y + top_h, self.w, clamped),
        )
    }

    pub(crate) fn split_left(self, width: f32) -> (Self, Self) {
        let avail = if self.w.is_finite() {
            self.w.max(0.0)
        } else {
            0.0
        };
        let clamped = if width.is_finite() {
            width.clamp(0.0, avail)
        } else {
            0.0
        };
        (
            Self::new(self.x, self.y, clamped, self.h),
            Self::new(self.x + clamped, self.y, (avail - clamped).max(0.0), self.h),
        )
    }

    pub(crate) fn to_skia(self) -> Rect {
        Rect::from_xywh(self.x, self.y, self.w.max(0.0), self.h.max(0.0))
    }
}

/// Per-frame pointer input state in logical pixels.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PointerState {
    pub x: f32,
    pub y: f32,
    pub left_down: bool,
    pub left_pressed: bool,
    pub left_released: bool,
    pub press_origin: Option<[f32; 2]>,
    pub scroll_y: f32,
}

impl PointerState {
    pub(crate) fn clicked_in(self, rect: UiRect) -> bool {
        self.left_released
            && rect.contains(self.x, self.y)
            && self
                .press_origin
                .is_some_and(|[px, py]| rect.contains(px, py))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ButtonStyle {
    Primary,
    Secondary,
    Danger,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SliderOutput {
    pub value: f64,
    pub changed: bool,
    pub dragging: bool,
}

pub(crate) fn draw_panel(
    canvas: &Canvas,
    rect: UiRect,
    fill: Color,
    border: Option<Color>,
    radius: f32,
) {
    let rrect = RRect::new_rect_xy(rect.to_skia(), radius, radius);
    let mut fill_paint = Paint::default();
    fill_paint.set_anti_alias(true);
    fill_paint.set_style(PaintStyle::Fill);
    fill_paint.set_color(fill);
    canvas.draw_rrect(rrect, &fill_paint);

    if let Some(border_color) = border {
        let mut stroke = Paint::default();
        stroke.set_anti_alias(true);
        stroke.set_style(PaintStyle::Stroke);
        stroke.set_stroke_width(1.0);
        stroke.set_color(border_color);
        let inset = RRect::new_rect_xy(rect.inset(0.5, 0.5).to_skia(), radius, radius);
        canvas.draw_rrect(inset, &stroke);
    }
}

pub(crate) fn draw_button(
    canvas: &Canvas,
    typo: &SkiaTypography,
    theme: &SkiaTheme,
    rect: UiRect,
    label: &str,
    style: ButtonStyle,
    pointer: PointerState,
    disabled: bool,
) -> bool {
    let hovered = !disabled && rect.contains(pointer.x, pointer.y);
    let pressed = hovered
        && pointer.left_down
        && pointer
            .press_origin
            .is_some_and(|[px, py]| rect.contains(px, py));
    let clicked = !disabled && pointer.clicked_in(rect);

    let (fill, border, text_color) = if disabled {
        (
            theme.bg_elevated,
            Some(theme.border_subtle),
            theme.text_disabled,
        )
    } else {
        match style {
            ButtonStyle::Primary => (
                if pressed {
                    theme.accent_pressed
                } else if hovered {
                    theme.accent_hover
                } else {
                    theme.accent
                },
                None,
                Color::WHITE,
            ),
            ButtonStyle::Secondary => (
                if pressed {
                    Color::from_rgb(38, 45, 58)
                } else if hovered {
                    Color::from_rgb(44, 52, 68)
                } else {
                    theme.bg_elevated
                },
                Some(if hovered {
                    theme.border_strong
                } else {
                    theme.border_subtle
                }),
                theme.text_primary,
            ),
            ButtonStyle::Danger => (
                if pressed {
                    Color::from_rgb(185, 45, 45)
                } else if hovered {
                    theme.danger_hover
                } else {
                    theme.danger
                },
                None,
                Color::WHITE,
            ),
        }
    };

    draw_panel(canvas, rect, fill, border, 6.0);
    let font = typo.body();
    typo.draw_text_centered(
        canvas,
        &font,
        label,
        rect.center_x(),
        rect.center_y(),
        text_color,
    );
    clicked
}

pub(crate) fn draw_segmented_control(
    canvas: &Canvas,
    typo: &SkiaTypography,
    theme: &SkiaTheme,
    rect: UiRect,
    labels: &[&str],
    selected: usize,
    pointer: PointerState,
    disabled: bool,
) -> Option<usize> {
    if labels.is_empty() {
        return None;
    }
    draw_panel(canvas, rect, theme.bg_input, Some(theme.border_subtle), 6.0);
    let inner = rect.inset(2.0, 2.0);
    let seg_w = inner.w / labels.len() as f32;
    let font = typo.small();
    let mut newly_selected = None;

    for (index, label) in labels.iter().enumerate() {
        let seg_rect = UiRect::new(inner.x + seg_w * index as f32, inner.y, seg_w, inner.h);
        let is_selected = index == selected;
        let hovered = !disabled && seg_rect.contains(pointer.x, pointer.y);
        if !disabled && pointer.clicked_in(seg_rect) && !is_selected {
            newly_selected = Some(index);
        }
        if is_selected {
            draw_panel(
                canvas,
                seg_rect,
                if disabled {
                    theme.bg_elevated
                } else {
                    theme.accent
                },
                None,
                4.5,
            );
        } else if hovered {
            draw_panel(
                canvas,
                seg_rect,
                Color::from_argb(35, 148, 163, 184),
                None,
                4.5,
            );
        }
        let text_color = if disabled {
            theme.text_disabled
        } else if is_selected {
            Color::WHITE
        } else if hovered {
            theme.text_primary
        } else {
            theme.text_secondary
        };
        typo.draw_text_centered(
            canvas,
            &font,
            label,
            seg_rect.center_x(),
            seg_rect.center_y(),
            text_color,
        );
    }
    newly_selected
}

pub(crate) fn draw_slider(
    canvas: &Canvas,
    typo: &SkiaTypography,
    theme: &SkiaTheme,
    rect: UiRect,
    label: &str,
    value: f64,
    min: f64,
    max: f64,
    pointer: PointerState,
    was_dragging: bool,
    disabled: bool,
) -> SliderOutput {
    let (header_rect, track_area) = rect.split_top(18.0);
    let (lo, hi) = if min.is_finite() && max.is_finite() {
        if min <= max { (min, max) } else { (max, min) }
    } else if min.is_finite() {
        (min, min)
    } else if max.is_finite() {
        (max, max)
    } else {
        (0.0, 1.0)
    };
    let mut current = if value.is_finite() {
        value.clamp(lo, hi)
    } else {
        lo
    };
    let mut changed = false;
    let track_x0 = track_area.x + 6.0;
    let track_x1 = (track_area.right() - 6.0).max(track_x0 + 1.0);
    let track_w = track_x1 - track_x0;

    let dragging = if disabled {
        false
    } else if was_dragging {
        pointer.left_down
    } else {
        pointer.left_pressed && track_area.contains(pointer.x, pointer.y)
    };

    let span = hi - lo;
    if dragging && span > 0.0 {
        let t = ((pointer.x - track_x0) / track_w).clamp(0.0, 1.0) as f64;
        let next = if span.is_finite() {
            (lo + t * span).clamp(lo, hi)
        } else {
            (lo * (1.0 - t) + hi * t).clamp(lo, hi)
        };
        if next.is_finite() && (next - current).abs() > 1e-9 {
            current = next;
            changed = true;
        }
    }

    let label_font = typo.small();
    let label_color = if disabled {
        theme.text_disabled
    } else {
        theme.text_secondary
    };
    let value_color = if disabled {
        theme.text_disabled
    } else {
        theme.text_primary
    };
    typo.draw_text_left(
        canvas,
        &label_font,
        label,
        header_rect.x,
        header_rect.center_y(),
        label_color,
    );
    let formatted = format!("{current:.2}");
    typo.draw_text_right(
        canvas,
        &label_font,
        &formatted,
        header_rect.right(),
        header_rect.center_y(),
        value_color,
    );

    let fraction = if span > 0.0 && span.is_finite() {
        ((current - lo) / span).clamp(0.0, 1.0) as f32
    } else if span > 0.0 {
        ((current / 2.0 - lo / 2.0) / (hi / 2.0 - lo / 2.0)).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let cy = track_area.center_y();
    let track_rect = UiRect::new(track_x0, cy - 2.5, track_w, 5.0);
    draw_panel(
        canvas,
        track_rect,
        theme.bg_input,
        Some(theme.border_subtle),
        2.5,
    );

    let fill_rect = UiRect::new(track_x0, cy - 2.5, (track_w * fraction).max(0.0), 5.0);
    if fill_rect.w > 0.5 {
        draw_panel(
            canvas,
            fill_rect,
            if disabled {
                theme.border_strong
            } else {
                theme.accent
            },
            None,
            2.5,
        );
    }

    let thumb_x = track_x0 + track_w * fraction;
    let thumb_radius = if dragging { 7.0 } else { 6.0 };
    let mut thumb_paint = Paint::default();
    thumb_paint.set_anti_alias(true);
    thumb_paint.set_color(if disabled {
        theme.text_disabled
    } else if dragging {
        Color::WHITE
    } else {
        theme.text_primary
    });
    canvas.draw_circle(Point::new(thumb_x, cy), thumb_radius, &thumb_paint);

    let mut ring_paint = Paint::default();
    ring_paint.set_anti_alias(true);
    ring_paint.set_style(PaintStyle::Stroke);
    ring_paint.set_stroke_width(1.5);
    ring_paint.set_color(if disabled {
        theme.border_subtle
    } else {
        theme.accent
    });
    canvas.draw_circle(Point::new(thumb_x, cy), thumb_radius, &ring_paint);

    SliderOutput {
        value: current,
        changed,
        dragging,
    }
}

pub(crate) fn draw_checkbox(
    canvas: &Canvas,
    typo: &SkiaTypography,
    theme: &SkiaTheme,
    rect: UiRect,
    label: &str,
    checked: bool,
    pointer: PointerState,
    disabled: bool,
) -> bool {
    let hovered = !disabled && rect.contains(pointer.x, pointer.y);
    let toggled = !disabled && pointer.clicked_in(rect);
    let box_rect = UiRect::new(rect.x, rect.center_y() - 8.0, 16.0, 16.0);
    draw_panel(
        canvas,
        box_rect,
        if checked {
            if disabled {
                theme.border_strong
            } else {
                theme.accent
            }
        } else {
            theme.bg_input
        },
        Some(if hovered {
            theme.border_strong
        } else {
            theme.border_subtle
        }),
        4.0,
    );
    if checked {
        let mut check_paint = Paint::default();
        check_paint.set_anti_alias(true);
        check_paint.set_style(PaintStyle::Stroke);
        check_paint.set_stroke_width(2.0);
        check_paint.set_stroke_cap(skia_safe::paint::Cap::Round);
        check_paint.set_stroke_join(skia_safe::paint::Join::Round);
        check_paint.set_color(Color::WHITE);
        let mut path = skia_safe::PathBuilder::new();
        path.move_to(Point::new(box_rect.x + 3.5, box_rect.y + 8.5));
        path.line_to(Point::new(box_rect.x + 6.8, box_rect.y + 11.8));
        path.line_to(Point::new(box_rect.x + 12.5, box_rect.y + 4.5));
        let path = path.detach();
        canvas.draw_path(&path, &check_paint);
    }
    let font = typo.body();
    typo.draw_text_left(
        canvas,
        &font,
        label,
        box_rect.right() + 8.0,
        rect.center_y(),
        if disabled {
            theme.text_disabled
        } else {
            theme.text_primary
        },
    );
    toggled
}

pub(crate) fn draw_badge(
    canvas: &Canvas,
    typo: &SkiaTypography,
    x: f32,
    y: f32,
    text: &str,
    bg: Color,
    fg: Color,
) -> f32 {
    let font = typo.small();
    let text_w = typo.measure_width(&font, text);
    let badge_w = text_w + 14.0;
    let rect = UiRect::new(x, y, badge_w, 20.0);
    draw_panel(canvas, rect, bg, None, 10.0);
    typo.draw_text_centered(canvas, &font, text, rect.center_x(), rect.center_y(), fg);
    badge_w
}
