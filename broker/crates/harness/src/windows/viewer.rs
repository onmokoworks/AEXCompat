use super::app::HarnessApp;
use eframe::egui;
use eframe::egui::{Color32, RichText};
use std::path::{Path, PathBuf};

pub(super) fn load_preview(
    ctx: &egui::Context,
    texture_name: &str,
    path: &Path,
) -> Result<egui::TextureHandle, String> {
    let image = decode_preview_image(path)?;
    Ok(ctx.load_texture(texture_name, image, PREVIEW_TEXTURE_OPTIONS))
}

/// Previews scaled above 100% keep each source pixel square so 1px results
/// (dither, halftone, anti-aliasing) stay readable; downscaled previews stay
/// smooth.
pub(super) const PREVIEW_TEXTURE_OPTIONS: egui::TextureOptions = egui::TextureOptions {
    magnification: egui::TextureFilter::Nearest,
    ..egui::TextureOptions::LINEAR
};

pub(super) fn decode_preview_image(path: &Path) -> Result<egui::ColorImage, String> {
    let image = image::open(path).map_err(|error| format!("image decode failed: {error}"))?;
    let rgba = image.into_rgba8();
    if rgba.width() == 0 || rgba.height() == 0 {
        return Err("decoded image has zero width or height".into());
    }
    let size = [rgba.width() as usize, rgba.height() as usize];
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        size,
        rgba.as_raw(),
    ))
}

pub(super) fn is_supported_input_image(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                matches!(
                    extension.to_ascii_lowercase().as_str(),
                    "png" | "jpg" | "jpeg" | "bmp" | "tif" | "tiff" | "webp"
                )
            })
}

pub(super) fn canonical_deverbatim(path: &Path) -> Result<PathBuf, String> {
    let canonical = path
        .canonicalize()
        .map_err(|error| format!("path could not be resolved: {error}"))?;
    let text = canonical.as_os_str().to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        Ok(PathBuf::from(format!(r"\\{rest}")))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        Ok(PathBuf::from(rest))
    } else {
        Ok(canonical)
    }
}

pub(super) fn show_preview(ui: &mut egui::Ui, label: &str, texture: Option<&egui::TextureHandle>) {
    ui.label(RichText::new(label).strong());
    let Some(texture) = texture else {
        ui.label("Not available");
        return;
    };
    let available = ui.available_width().max(1.0);
    let scale = (available / texture.size()[0] as f32).min(1.0);
    ui.image((
        texture.id(),
        egui::vec2(
            texture.size()[0] as f32 * scale,
            texture.size()[1] as f32 * scale,
        ),
    ));
}

pub(super) fn show_viewer_texture(
    ui: &mut egui::Ui,
    label: &str,
    texture: Option<&egui::TextureHandle>,
    zoom: &mut f32,
    pan: &mut egui::Vec2,
) {
    let Some(texture) = texture else {
        ui.centered_and_justified(|ui| {
            ui.weak(label);
        });
        return;
    };
    let source = egui::vec2(texture.size()[0] as f32, texture.size()[1] as f32);
    let available = ui.available_size().max(egui::vec2(1.0, 1.0));
    let (viewport, response) = ui.allocate_exact_size(available, egui::Sense::click_and_drag());
    if response.double_clicked() {
        *zoom = 1.0;
        *pan = egui::Vec2::ZERO;
    }
    if response.hovered() {
        let scroll = ui.input(|input| input.raw_scroll_delta.y);
        if scroll != 0.0 {
            let previous_zoom = *zoom;
            *zoom = (*zoom * (scroll * 0.0025).exp()).clamp(0.25, 8.0);
            if let Some(pointer) = response.hover_pos() {
                let pointer_from_center = pointer - viewport.center();
                *pan = pointer_from_center - (pointer_from_center - *pan) * (*zoom / previous_zoom);
            }
        }
    }
    if response.dragged_by(egui::PointerButton::Primary)
        || response.dragged_by(egui::PointerButton::Middle)
    {
        *pan += response.drag_delta();
    }
    let painter = ui.painter().with_clip_rect(viewport);
    let fit_scale = (available.x / source.x).min(available.y / source.y);
    let display = source * fit_scale * *zoom;
    let image_rect = egui::Rect::from_center_size(viewport.center() + *pan, display);
    let visible_image = image_rect.intersect(viewport);
    if visible_image.is_positive() {
        paint_checkerboard(ui.ctx(), &painter, visible_image, ui.visuals().dark_mode);
    }
    painter.image(
        texture.id(),
        image_rect,
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    if !label.is_empty() {
        let font = egui::FontId::proportional(11.0);
        let galley = painter.layout_no_wrap(label.to_owned(), font.clone(), Color32::WHITE);
        let tag_rect = egui::Rect::from_min_size(
            viewport.left_top() + egui::vec2(8.0, 8.0),
            galley.size() + egui::vec2(12.0, 6.0),
        );
        painter.rect_filled(tag_rect, 4.0, Color32::from_black_alpha(150));
        painter.text(
            tag_rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            font,
            Color32::WHITE,
        );
    }
}

fn paint_checkerboard(
    ctx: &egui::Context,
    painter: &egui::Painter,
    rect: egui::Rect,
    dark_mode: bool,
) {
    let cache_id = egui::Id::new(("aexcompat-checkerboard", dark_mode));
    let texture = match ctx.data(|data| data.get_temp::<egui::TextureHandle>(cache_id)) {
        Some(handle) => handle,
        None => {
            let (light, dark) = if dark_mode {
                (Color32::from_rgb(38, 41, 48), Color32::from_rgb(28, 30, 36))
            } else {
                (
                    Color32::from_rgb(232, 235, 240),
                    Color32::from_rgb(206, 210, 218),
                )
            };
            let image = egui::ColorImage {
                size: [2, 2],
                source_size: egui::vec2(2.0, 2.0),
                pixels: vec![light, dark, dark, light],
            };
            let options = egui::TextureOptions {
                magnification: egui::TextureFilter::Nearest,
                minification: egui::TextureFilter::Nearest,
                wrap_mode: egui::TextureWrapMode::Repeat,
                mipmap_mode: None,
            };
            let handle = ctx.load_texture(
                if dark_mode {
                    "aexcompat-checkerboard-dark"
                } else {
                    "aexcompat-checkerboard-light"
                },
                image,
                options,
            );
            ctx.data_mut(|data| data.insert_temp(cache_id, handle.clone()));
            handle
        }
    };
    let repeat_tile = 24.0;
    let uv = egui::Rect::from_min_max(
        egui::pos2(0.0, 0.0),
        egui::pos2(rect.width() / repeat_tile, rect.height() / repeat_tile),
    );
    painter.image(texture.id(), rect, uv, Color32::WHITE);
}

pub(super) fn run_gui(repository: PathBuf) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([1060.0, 640.0]),
        ..Default::default()
    };
    eframe::run_native(
        "AEXCompat Image Harness",
        options,
        Box::new(move |_cc| Ok(Box::new(HarnessApp::new(repository)))),
    )
}

#[cfg(test)]
mod viewer_tests {
    use super::*;

    #[test]
    fn show_viewer_texture_paints_checkerboard_without_deadlocking() {
        let ctx = egui::Context::default();
        let preview = ctx.load_texture(
            "test-preview",
            egui::ColorImage::filled(
                [16, 16],
                Color32::from_rgba_unmultiplied(120, 180, 240, 128),
            ),
            egui::TextureOptions::LINEAR,
        );
        let mut zoom = 1.0_f32;
        let mut pan = egui::Vec2::ZERO;
        for dark_mode in [true, false, true] {
            ctx.set_visuals(if dark_mode {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
            let _ = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    show_viewer_texture(ui, "Preview", Some(&preview), &mut zoom, &mut pan);
                });
            });
        }
    }
}
