use super::theme::{SkiaTheme, SkiaTypography};
use super::widgets::{PointerState, UiRect, draw_panel};
use skia_safe::{
    AlphaType, Canvas, ColorType, Data, FilterMode, Image, ImageInfo, Matrix, MipmapMode, Paint,
    PaintStyle, Rect, SamplingOptions, Shader, TileMode,
};

/// Zero-flicker Skia image preview viewer with a single-draw-call repeating
/// checkerboard shader, smooth zoom/pan, and a fixed-height footer bar.
pub(crate) struct SkiaPreviewViewer {
    image: Option<Image>,
    checkerboard_shader: Option<Shader>,
    image_size: [u32; 2],
    zoom: f32,
    pan: [f32; 2],
    fit_mode: bool,
    panning: bool,
    last_pointer: [f32; 2],
}

impl Default for SkiaPreviewViewer {
    fn default() -> Self {
        Self {
            image: None,
            checkerboard_shader: build_checkerboard_shader(),
            image_size: [0, 0],
            zoom: 1.0,
            pan: [0.0, 0.0],
            fit_mode: true,
            panning: false,
            last_pointer: [0.0, 0.0],
        }
    }
}

impl SkiaPreviewViewer {
    pub(crate) fn update_rgba(&mut self, width: u32, height: u32, rgba: &[u8]) -> bool {
        let Some(expected) = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
        else {
            return false;
        };
        if width == 0 || height == 0 || rgba.len() != expected {
            return false;
        }
        let info = ImageInfo::new(
            (width as i32, height as i32),
            ColorType::RGBA8888,
            AlphaType::Unpremul,
            None,
        );
        let data = Data::new_copy(rgba);
        let row_bytes = width as usize * 4;
        if let Some(img) = skia_safe::images::raster_from_data(&info, data, row_bytes) {
            self.image = Some(img);
            self.image_size = [width, height];
            true
        } else {
            false
        }
    }

    #[cfg(test)]
    pub(crate) fn clear(&mut self) {
        self.image = None;
        self.image_size = [0, 0];
    }

    pub(crate) fn reset_view(&mut self) {
        self.zoom = 1.0;
        self.pan = [0.0, 0.0];
        self.fit_mode = true;
        self.panning = false;
    }

    pub(crate) fn cancel_pan(&mut self) {
        self.panning = false;
    }

    #[cfg(test)]
    pub(crate) fn set_fit(&mut self, fit: bool) {
        self.fit_mode = fit;
        if fit {
            self.pan = [0.0, 0.0];
        }
    }

    #[cfg(test)]
    pub(crate) fn has_image(&self) -> bool {
        self.image.is_some()
    }

    fn current_fit_scale(&self, viewport: UiRect) -> f32 {
        if self.image_size[0] == 0 || self.image_size[1] == 0 {
            return 1.0;
        }
        let pad = 24.0;
        let avail_w = (viewport.w - pad * 2.0).max(1.0);
        let avail_h = (viewport.h - pad * 2.0).max(1.0);
        (avail_w / self.image_size[0] as f32)
            .min(avail_h / self.image_size[1] as f32)
            .min(1.0)
    }

    pub(crate) fn draw(
        &mut self,
        canvas: &Canvas,
        typo: &SkiaTypography,
        theme: &SkiaTheme,
        rect: UiRect,
        is_rendering: bool,
        status_label: &str,
        pointer: PointerState,
    ) {
        let (viewport, footer) = rect.split_bottom(30.0);
        let fit_scale = self.current_fit_scale(viewport);

        // Handle scroll-to-zoom and drag-to-pan inside viewport.
        if viewport.contains(pointer.x, pointer.y) {
            if pointer.scroll_y.abs() > 0.01 {
                if self.fit_mode {
                    self.zoom = fit_scale;
                    self.fit_mode = false;
                }
                let factor = if pointer.scroll_y > 0.0 {
                    1.12
                } else {
                    1.0 / 1.12
                };
                self.zoom = (self.zoom * factor).clamp(0.1, 16.0);
            }
            if pointer.left_pressed {
                self.panning = true;
                self.last_pointer = [pointer.x, pointer.y];
            }
        }
        if self.panning {
            if pointer.left_down {
                let dx = pointer.x - self.last_pointer[0];
                let dy = pointer.y - self.last_pointer[1];
                if dx.abs() > 0.01 || dy.abs() > 0.01 {
                    if self.fit_mode {
                        self.zoom = fit_scale;
                        self.fit_mode = false;
                    }
                    self.pan[0] += dx;
                    self.pan[1] += dy;
                    self.last_pointer = [pointer.x, pointer.y];
                }
            } else {
                self.panning = false;
            }
        }

        // Viewport background.
        draw_panel(canvas, viewport, theme.bg_canvas, None, 0.0);

        canvas.save();
        canvas.clip_rect(viewport.to_skia(), None, true);

        if let Some(image) = &self.image {
            let img_w = self.image_size[0] as f32;
            let img_h = self.image_size[1] as f32;
            let scale = if self.fit_mode { fit_scale } else { self.zoom };
            let draw_w = img_w * scale;
            let draw_h = img_h * scale;
            let draw_x = viewport.center_x() - draw_w * 0.5 + self.pan[0];
            let draw_y = viewport.center_y() - draw_h * 0.5 + self.pan[1];
            let dst = Rect::from_xywh(draw_x, draw_y, draw_w, draw_h);

            if let Some(shader) = &self.checkerboard_shader {
                let mut checker_paint = Paint::default();
                checker_paint
                    .set_shader(shader.with_local_matrix(&Matrix::translate((dst.left, dst.top))));
                canvas.draw_rect(dst, &checker_paint);
            }

            let sampling = if scale >= 2.0 {
                SamplingOptions::new(FilterMode::Nearest, MipmapMode::None)
            } else {
                SamplingOptions::new(FilterMode::Linear, MipmapMode::Linear)
            };
            let mut paint = Paint::default();
            paint.set_anti_alias(true);
            canvas.draw_image_rect_with_sampling_options(image, None, dst, sampling, &paint);

            let mut frame = Paint::default();
            frame.set_style(PaintStyle::Stroke);
            frame.set_stroke_width(1.0);
            frame.set_color(theme.border_strong);
            canvas.draw_rect(dst, &frame);
        } else {
            let title_font = typo.title();
            let sub_font = typo.small();
            typo.draw_text_centered(
                canvas,
                &title_font,
                "AEX と入力画像を選択（またはドロップ）",
                viewport.center_x(),
                viewport.center_y() - 10.0,
                theme.text_secondary,
            );
            typo.draw_text_centered(
                canvas,
                &sub_font,
                "Skia GPU レンダラーでリアルタイムプレビューを表示します",
                viewport.center_x(),
                viewport.center_y() + 14.0,
                theme.text_muted,
            );
        }

        canvas.restore();

        // Fixed-height footer bar (prevents size jitter during re-rendering).
        draw_panel(
            canvas,
            footer,
            theme.bg_panel,
            Some(theme.border_subtle),
            0.0,
        );
        let small = typo.small();
        let dims = if self.image.is_some() {
            format!("{} × {}", self.image_size[0], self.image_size[1])
        } else {
            "未読込".to_string()
        };
        typo.draw_text_left(
            canvas,
            &small,
            &dims,
            footer.x + 12.0,
            footer.center_y(),
            theme.text_secondary,
        );

        let zoom_text = if self.fit_mode {
            "Fit".to_string()
        } else {
            format!("{:.0}%", self.zoom * 100.0)
        };
        typo.draw_text_left(
            canvas,
            &small,
            &zoom_text,
            footer.x + 116.0,
            footer.center_y(),
            theme.text_muted,
        );

        // Fixed-width rendering indicator dot on the right.
        let dot_color = if is_rendering {
            theme.accent
        } else {
            theme.success
        };
        let mut dot_paint = Paint::default();
        dot_paint.set_anti_alias(true);
        dot_paint.set_color(dot_color);
        canvas.draw_circle(
            skia_safe::Point::new(footer.right() - 14.0, footer.center_y()),
            4.5,
            &dot_paint,
        );
        typo.draw_text_right(
            canvas,
            &small,
            status_label,
            footer.right() - 26.0,
            footer.center_y(),
            if is_rendering {
                theme.accent_hover
            } else {
                theme.text_secondary
            },
        );
    }
}

fn build_checkerboard_shader() -> Option<Shader> {
    // 20x20 repeating RGBA tile (two 10x10 quadrants light, two dark).
    const TILE: usize = 10;
    const SIZE: usize = TILE * 2;
    let light: [u8; 4] = [44, 48, 58, 255];
    let dark: [u8; 4] = [32, 36, 44, 255];
    let mut pixels = vec![0u8; SIZE * SIZE * 4];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let color = if ((x / TILE) + (y / TILE)) % 2 == 0 {
                light
            } else {
                dark
            };
            let off = (y * SIZE + x) * 4;
            pixels[off..off + 4].copy_from_slice(&color);
        }
    }
    let info = ImageInfo::new(
        (SIZE as i32, SIZE as i32),
        ColorType::RGBA8888,
        AlphaType::Opaque,
        None,
    );
    let image = skia_safe::images::raster_from_data(&info, Data::new_copy(&pixels), SIZE * 4)?;
    image.to_shader(
        (TileMode::Repeat, TileMode::Repeat),
        SamplingOptions::new(FilterMode::Nearest, MipmapMode::None),
        None,
    )
}
