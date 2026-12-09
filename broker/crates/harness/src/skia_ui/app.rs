use super::drawbot::paint_drawbot_commands_skia;
use super::surface::SkiaGlWindow;
use super::theme::{SkiaTheme, SkiaTypography};
use super::viewer::SkiaPreviewViewer;
use super::widgets::{
    ButtonStyle, PointerState, UiRect, draw_badge, draw_button, draw_checkbox, draw_panel,
    draw_segmented_control, draw_slider,
};
use aexcompat_broker::image_render::{CustomUiDrawResult, InteractiveParameter};
use std::path::PathBuf;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::WindowId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SkiaBitDepth {
    Bpc8,
    Bpc16,
    Bpc32f,
}

impl SkiaBitDepth {
    fn index(self) -> usize {
        match self {
            Self::Bpc8 => 0,
            Self::Bpc16 => 1,
            Self::Bpc32f => 2,
        }
    }

    fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Bpc16,
            2 => Self::Bpc32f,
            _ => Self::Bpc8,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SkiaPreviewScale {
    Full,
    Half,
    Quarter,
}

impl SkiaPreviewScale {
    fn index(self) -> usize {
        match self {
            Self::Full => 0,
            Self::Half => 1,
            Self::Quarter => 2,
        }
    }

    fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Half,
            2 => Self::Quarter,
            _ => Self::Full,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingDialog {
    PickAex,
    PickImage,
}

struct SkiaHarnessApp {
    gl_window: Option<SkiaGlWindow>,
    theme: SkiaTheme,
    typo: SkiaTypography,
    viewer: SkiaPreviewViewer,
    pointer: PointerState,
    active_slider_slot: Option<u32>,
    inspector_scroll: f32,
    pending_dialog: Option<PendingDialog>,

    plugin_path: Option<PathBuf>,
    input_image_path: Option<PathBuf>,
    smart_render: bool,
    bit_depth: SkiaBitDepth,
    preview_scale: SkiaPreviewScale,
    parameters: Vec<InteractiveParameter>,
    default_parameters: Vec<InteractiveParameter>,
    custom_ui_draw: Option<CustomUiDrawResult>,
    status_message: String,
    is_rendering: bool,
}

impl SkiaHarnessApp {
    fn new() -> Self {
        Self {
            gl_window: None,
            theme: SkiaTheme::default(),
            typo: SkiaTypography::new(),
            viewer: SkiaPreviewViewer::default(),
            pointer: PointerState::default(),
            active_slider_slot: None,
            inspector_scroll: 0.0,
            pending_dialog: None,
            plugin_path: None,
            input_image_path: None,
            smart_render: true,
            bit_depth: SkiaBitDepth::Bpc8,
            preview_scale: SkiaPreviewScale::Full,
            parameters: Vec::new(),
            default_parameters: Vec::new(),
            custom_ui_draw: None,
            status_message: "Skia GPU Ready".to_string(),
            is_rendering: false,
        }
    }

    fn reset_all(&mut self) {
        self.smart_render = true;
        self.bit_depth = SkiaBitDepth::Bpc8;
        self.preview_scale = SkiaPreviewScale::Full;
        self.active_slider_slot = None;
        self.inspector_scroll = 0.0;
        self.custom_ui_draw = None;
        self.viewer.reset_view();
        if !self.default_parameters.is_empty() {
            self.parameters = self.default_parameters.clone();
        }
        self.status_message = "全リセット完了".to_string();
    }

    fn load_input_image(&mut self, path: PathBuf) {
        match image::open(&path) {
            Ok(img) => {
                let rgba = img.to_rgba8();
                let (w, h) = rgba.dimensions();
                if self.viewer.update_rgba(w, h, rgba.as_raw()) {
                    self.input_image_path = Some(path);
                    self.status_message = format!("画像読込: {w}x{h}");
                } else {
                    self.status_message = "画像の Skia 転送に失敗しました".to_string();
                }
            }
            Err(_) => {
                self.status_message = "入力画像の読み込みに失敗しました".to_string();
            }
        }
    }

    fn render_ui(&mut self, canvas: &skia_safe::Canvas, width: f32, height: f32) {
        let root = UiRect::new(0.0, 0.0, width, height);
        let (top_bar, body) = root.split_top(48.0);
        let (inspector, center) = body.split_left(332.0);

        // Top bar.
        draw_panel(
            canvas,
            top_bar,
            self.theme.bg_panel,
            Some(self.theme.border_subtle),
            0.0,
        );
        let title_font = self.typo.title();
        self.typo.draw_text_left(
            canvas,
            &title_font,
            "AEXCompat",
            top_bar.x + 14.0,
            top_bar.center_y(),
            self.theme.text_primary,
        );
        let badge_w = draw_badge(
            canvas,
            &self.typo,
            top_bar.x + 104.0,
            top_bar.center_y() - 10.0,
            "Skia GPU",
            self.theme.bg_elevated,
            self.theme.accent_hover,
        );

        let mut cursor_x = top_bar.x + 114.0 + badge_w;
        let btn_y = top_bar.center_y() - 14.0;

        let open_aex = UiRect::new(cursor_x, btn_y, 92.0, 28.0);
        if draw_button(
            canvas,
            &self.typo,
            &self.theme,
            open_aex,
            "AEX 選択",
            ButtonStyle::Primary,
            self.pointer,
            self.is_rendering,
        ) {
            self.pending_dialog = Some(PendingDialog::PickAex);
        }
        cursor_x = open_aex.right() + 8.0;

        let open_img = UiRect::new(cursor_x, btn_y, 88.0, 28.0);
        if draw_button(
            canvas,
            &self.typo,
            &self.theme,
            open_img,
            "画像選択",
            ButtonStyle::Secondary,
            self.pointer,
            self.is_rendering,
        ) {
            self.pending_dialog = Some(PendingDialog::PickImage);
        }
        cursor_x = open_img.right() + 12.0;

        let mode_rect = UiRect::new(cursor_x, btn_y, 136.0, 28.0);
        if let Some(next_mode) = draw_segmented_control(
            canvas,
            &self.typo,
            &self.theme,
            mode_rect,
            &["Classic", "SmartFX"],
            usize::from(self.smart_render),
            self.pointer,
            self.is_rendering,
        ) {
            self.smart_render = next_mode == 1;
            self.status_message = if self.smart_render {
                "SmartFX モード".to_string()
            } else {
                "Classic モード".to_string()
            };
        }
        cursor_x = mode_rect.right() + 8.0;

        let depth_rect = UiRect::new(cursor_x, btn_y, 126.0, 28.0);
        if let Some(next_depth) = draw_segmented_control(
            canvas,
            &self.typo,
            &self.theme,
            depth_rect,
            &["8", "16", "32f"],
            self.bit_depth.index(),
            self.pointer,
            self.is_rendering,
        ) {
            self.bit_depth = SkiaBitDepth::from_index(next_depth);
        }
        cursor_x = depth_rect.right() + 8.0;

        let scale_rect = UiRect::new(cursor_x, btn_y, 126.0, 28.0);
        if let Some(next_scale) = draw_segmented_control(
            canvas,
            &self.typo,
            &self.theme,
            scale_rect,
            &["Full", "1/2", "1/4"],
            self.preview_scale.index(),
            self.pointer,
            self.is_rendering,
        ) {
            self.preview_scale = SkiaPreviewScale::from_index(next_scale);
        }

        let reset_rect = UiRect::new(top_bar.right() - 102.0, btn_y, 88.0, 28.0);
        if draw_button(
            canvas,
            &self.typo,
            &self.theme,
            reset_rect,
            "全リセット",
            ButtonStyle::Danger,
            self.pointer,
            false,
        ) {
            self.reset_all();
        }

        // Left inspector panel.
        draw_panel(
            canvas,
            inspector,
            self.theme.bg_panel,
            Some(self.theme.border_subtle),
            0.0,
        );
        if inspector.contains(self.pointer.x, self.pointer.y) && self.pointer.scroll_y.abs() > 0.01
        {
            self.inspector_scroll = (self.inspector_scroll - self.pointer.scroll_y * 28.0).max(0.0);
        }

        canvas.save();
        canvas.clip_rect(inspector.inset(1.0, 1.0).to_skia(), None, true);
        let mut y = inspector.y + 14.0 - self.inspector_scroll;
        let inner_x = inspector.x + 14.0;
        let inner_w = (inspector.w - 28.0).max(1.0);

        let header_font = self.typo.body();
        let small = self.typo.small();
        let plugin_title = self
            .plugin_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("エフェクト未選択");
        self.typo.draw_text_left(
            canvas,
            &header_font,
            plugin_title,
            inner_x,
            y + 9.0,
            self.theme.text_primary,
        );
        y += 22.0;
        let image_title = self
            .input_image_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("入力画像未選択");
        self.typo.draw_text_left(
            canvas,
            &small,
            image_title,
            inner_x,
            y + 8.0,
            self.theme.text_muted,
        );
        y += 24.0;

        let inspector_pointer = if inspector.contains(self.pointer.x, self.pointer.y) {
            self.pointer
        } else {
            PointerState {
                left_pressed: false,
                left_released: false,
                press_origin: None,
                ..self.pointer
            }
        };

        if let Some(draw_res) = &self.custom_ui_draw {
            let custom_rect = UiRect::new(inner_x, y, inner_w, 128.0);
            draw_panel(
                canvas,
                custom_rect,
                self.theme.bg_canvas,
                Some(self.theme.border_subtle),
                6.0,
            );
            paint_drawbot_commands_skia(
                canvas,
                custom_rect.inset(2.0, 2.0),
                draw_res.surface_size,
                &draw_res.commands,
            );
            y = custom_rect.bottom() + 14.0;
        }

        if self.parameters.is_empty() {
            let small = self.typo.small();
            self.typo.draw_text_left(
                canvas,
                &small,
                "AEX を選択するとパラメータが表示されます",
                inner_x,
                y + 10.0,
                self.theme.text_muted,
            );
        } else {
            let mut next_active = self.active_slider_slot;
            for param in &mut self.parameters {
                if !param.visible {
                    continue;
                }
                let disabled = self.is_rendering || !param.enabled;
                match param.kind.as_str() {
                    "slider" | "float_slider" | "angle" => {
                        let slider_rect = UiRect::new(inner_x, y, inner_w, 42.0);
                        let out = draw_slider(
                            canvas,
                            &self.typo,
                            &self.theme,
                            slider_rect,
                            &param.name,
                            param.value,
                            param.minimum,
                            param.maximum,
                            inspector_pointer,
                            self.active_slider_slot == Some(param.slot),
                            disabled,
                        );
                        if out.dragging {
                            next_active = Some(param.slot);
                        } else if self.active_slider_slot == Some(param.slot) {
                            next_active = None;
                        }
                        if out.changed {
                            param.value = out.value;
                            param.use_declared_default = false;
                        }
                        y += 50.0;
                    }
                    "checkbox" => {
                        let checked = param.value >= 0.5;
                        let cb_rect = UiRect::new(inner_x, y, inner_w, 26.0);
                        if draw_checkbox(
                            canvas,
                            &self.typo,
                            &self.theme,
                            cb_rect,
                            &param.name,
                            checked,
                            inspector_pointer,
                            disabled,
                        ) {
                            param.value = if checked { 0.0 } else { 1.0 };
                            param.use_declared_default = false;
                        }
                        y += 32.0;
                    }
                    _ => {
                        let small = self.typo.small();
                        self.typo.draw_text_left(
                            canvas,
                            &small,
                            &param.name,
                            inner_x,
                            y + 10.0,
                            self.theme.text_secondary,
                        );
                        y += 24.0;
                    }
                }
            }
            self.active_slider_slot = next_active;
        }
        canvas.restore();

        // Center preview viewer.
        self.viewer.draw(
            canvas,
            &self.typo,
            &self.theme,
            center,
            self.is_rendering,
            &self.status_message,
            self.pointer,
        );
    }
}

impl ApplicationHandler for SkiaHarnessApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gl_window.is_none() {
            match SkiaGlWindow::create(event_loop, "AEXCompat (Skia GPU)", 1360.0, 860.0) {
                Ok(win) => {
                    win.window().request_redraw();
                    self.gl_window = Some(win);
                }
                Err(error) => {
                    eprintln!("Skia GPU window creation failed: {error}");
                    event_loop.exit();
                }
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                self.gl_window.take();
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if let Some(win) = self.gl_window.as_mut() {
                    win.resize(size.width, size.height);
                    win.window().request_redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(win) = self.gl_window.as_ref() {
                    let scale = win.window().scale_factor().max(0.5);
                    self.pointer.x = (position.x / scale) as f32;
                    self.pointer.y = (position.y / scale) as f32;
                    win.window().request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(win) = self.gl_window.as_mut() {
                    let size = win.window().inner_size();
                    win.resize(size.width, size.height);
                    win.window().request_redraw();
                }
            }
            WindowEvent::Focused(false) => {
                self.pointer.left_down = false;
                self.pointer.left_pressed = false;
                self.pointer.left_released = false;
                self.pointer.press_origin = None;
                self.active_slider_slot = None;
                self.viewer.cancel_pan();
                if let Some(win) = self.gl_window.as_ref() {
                    win.window().request_redraw();
                }
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                match state {
                    ElementState::Pressed => {
                        self.pointer.left_down = true;
                        self.pointer.left_pressed = true;
                        self.pointer.press_origin = Some([self.pointer.x, self.pointer.y]);
                    }
                    ElementState::Released => {
                        self.pointer.left_down = false;
                        self.pointer.left_released = true;
                    }
                }
                if let Some(win) = self.gl_window.as_ref() {
                    win.window().request_redraw();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.pointer.scroll_y += match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(pos) => (pos.y / 24.0) as f32,
                };
                if let Some(win) = self.gl_window.as_ref() {
                    win.window().request_redraw();
                }
            }
            WindowEvent::DroppedFile(path) => {
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default();
                if matches!(ext.as_str(), "aex" | "plugin") {
                    let name = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("plugin")
                        .to_string();
                    self.plugin_path = Some(path);
                    self.status_message = format!("AEX ドロップ: {name}");
                } else {
                    self.load_input_image(path);
                }
                if let Some(win) = self.gl_window.as_ref() {
                    win.window().request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                if let Some(mut win) = self.gl_window.take() {
                    win.draw_frame(|canvas, logical_w, logical_h, _scale| {
                        self.render_ui(canvas, logical_w, logical_h);
                    });
                    self.gl_window = Some(win);
                }
                self.pointer.left_pressed = false;
                if self.pointer.left_released {
                    self.pointer.left_released = false;
                    self.pointer.press_origin = None;
                }
                self.pointer.scroll_y = 0.0;

                if let Some(dialog) = self.pending_dialog.take() {
                    match dialog {
                        PendingDialog::PickAex => {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("After Effects Plug-in", &["aex", "plugin"])
                                .pick_file()
                            {
                                let name = path
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("plugin")
                                    .to_string();
                                self.plugin_path = Some(path);
                                self.status_message = format!("AEX 選択: {name}");
                            }
                        }
                        PendingDialog::PickImage => {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter(
                                    "Image",
                                    &["png", "jpg", "jpeg", "bmp", "tif", "tiff", "webp"],
                                )
                                .pick_file()
                            {
                                self.load_input_image(path);
                            }
                        }
                    }
                    if let Some(win) = self.gl_window.as_ref() {
                        win.window().request_redraw();
                    }
                }
            }
            _ => {}
        }
    }
}

pub(crate) fn run_skia_ui() -> Result<(), String> {
    let event_loop =
        EventLoop::new().map_err(|error| format!("event loop init failed: {error}"))?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = SkiaHarnessApp::new();
    event_loop
        .run_app(&mut app)
        .map_err(|error| format!("Skia UI event loop error: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aexcompat_broker::image_render::{DrawbotCommand, DrawbotPathSegment};
    use skia_safe::surfaces;

    #[test]
    fn skia_typography_loads_bundled_gen_interface_jp_font() {
        let typo = SkiaTypography::new();
        assert!(
            typo.bundled_loaded(),
            "bundled Gen Interface JP TTF must load into Skia FontMgr"
        );
        let w = typo.measure_width(&typo.body(), "AEXCompat 日本語テスト");
        assert!(w > 20.0, "expected positive measured text width, got {w}");
    }

    #[test]
    fn skia_widgets_hit_test_and_render_to_offscreen_surface() {
        let mut surface = surfaces::raster_n32_premul((320, 180)).expect("raster surface");
        let typo = SkiaTypography::new();
        let theme = SkiaTheme::default();
        let canvas = surface.canvas();
        canvas.clear(theme.bg_canvas);

        let btn_rect = UiRect::new(10.0, 10.0, 100.0, 32.0);
        let click = PointerState {
            x: 50.0,
            y: 24.0,
            left_released: true,
            press_origin: Some([50.0, 24.0]),
            ..Default::default()
        };
        assert!(draw_button(
            canvas,
            &typo,
            &theme,
            btn_rect,
            "実行",
            ButtonStyle::Primary,
            click,
            false
        ));
        assert!(!draw_button(
            canvas,
            &typo,
            &theme,
            btn_rect,
            "実行",
            ButtonStyle::Secondary,
            click,
            true
        ));
        // Releasing a drag started outside the button must not trigger click.
        let drag_release = PointerState {
            x: 50.0,
            y: 24.0,
            left_released: true,
            press_origin: Some([250.0, 150.0]),
            ..Default::default()
        };
        assert!(!draw_button(
            canvas,
            &typo,
            &theme,
            btn_rect,
            "実行",
            ButtonStyle::Danger,
            drag_release,
            false
        ));

        let seg_rect = UiRect::new(10.0, 52.0, 150.0, 28.0);
        let seg_click = PointerState {
            x: 130.0,
            y: 66.0,
            left_released: true,
            press_origin: Some([130.0, 66.0]),
            ..Default::default()
        };
        assert_eq!(
            draw_segmented_control(
                canvas,
                &typo,
                &theme,
                seg_rect,
                &["Full", "1/2", "1/4"],
                0,
                seg_click,
                false
            ),
            Some(2)
        );

        let slider_rect = UiRect::new(10.0, 92.0, 200.0, 42.0);
        let drag = PointerState {
            x: 110.0,
            y: 120.0,
            left_down: true,
            left_pressed: true,
            press_origin: Some([110.0, 120.0]),
            ..Default::default()
        };
        let out = draw_slider(
            canvas,
            &typo,
            &theme,
            slider_rect,
            "強度",
            0.0,
            0.0,
            100.0,
            drag,
            false,
            false,
        );
        assert!(out.dragging);
        assert!(out.changed);
        assert!((out.value - 50.0).abs() < 2.0, "got {}", out.value);

        // Inverted, NaN, and overflowing slider bounds must never panic.
        let inverted = draw_slider(
            canvas,
            &typo,
            &theme,
            slider_rect,
            "逆転",
            f64::NAN,
            100.0,
            0.0,
            drag,
            false,
            false,
        );
        assert!(inverted.value.is_finite());
        let extreme = draw_slider(
            canvas,
            &typo,
            &theme,
            slider_rect,
            "極値",
            0.0,
            f64::MIN,
            f64::MAX,
            drag,
            false,
            false,
        );
        assert!(extreme.value.is_finite());
        let (a, b) = UiRect::new(0.0, 0.0, -5.0, f32::NAN).split_top(10.0);
        assert_eq!(a.h, 0.0);
        assert_eq!(b.h, 0.0);

        let cb_rect = UiRect::new(10.0, 144.0, 140.0, 24.0);
        let cb_click = PointerState {
            x: 20.0,
            y: 156.0,
            left_released: true,
            press_origin: Some([20.0, 156.0]),
            ..Default::default()
        };
        assert!(draw_checkbox(
            canvas, &typo, &theme, cb_rect, "有効", true, cb_click, false
        ));
    }

    #[test]
    fn skia_drawbot_and_viewer_render_expected_pixels_offscreen() {
        let mut surface = surfaces::raster_n32_premul((128, 128)).expect("raster surface");
        let canvas = surface.canvas();
        canvas.clear(skia_safe::Color::BLACK);

        let commands = vec![
            DrawbotCommand::PaintRect {
                color: [1.0, 0.0, 0.0, 1.0],
                rect: [0.0, 0.0, 64.0, 64.0],
            },
            DrawbotCommand::FillPath {
                color: [0.0, 1.0, 0.0, 1.0],
                fill_type: 1,
                segments: vec![
                    DrawbotPathSegment::MoveTo { p: [64.0, 64.0] },
                    DrawbotPathSegment::LineTo { p: [128.0, 64.0] },
                    DrawbotPathSegment::LineTo { p: [128.0, 128.0] },
                    DrawbotPathSegment::LineTo { p: [64.0, 128.0] },
                    DrawbotPathSegment::Close,
                ],
            },
        ];
        paint_drawbot_commands_skia(
            canvas,
            UiRect::new(0.0, 0.0, 128.0, 128.0),
            [128, 128],
            &commands,
        );

        let info = skia_safe::ImageInfo::new(
            (128, 128),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Premul,
            None,
        );
        let mut pixels = vec![0u8; 128 * 128 * 4];
        assert!(surface.read_pixels(&info, &mut pixels, 128 * 4, (0, 0)));

        // Top-left (16, 16) should be red.
        let red_px = &pixels[(16 * 128 + 16) * 4..(16 * 128 + 16) * 4 + 4];
        assert!(
            red_px[0] > 240 && red_px[1] < 15 && red_px[2] < 15,
            "got {red_px:?}"
        );

        // Bottom-right (96, 96) should be green.
        let green_px = &pixels[(96 * 128 + 96) * 4..(96 * 128 + 96) * 4 + 4];
        assert!(
            green_px[1] > 240 && green_px[0] < 15 && green_px[2] < 15,
            "got {green_px:?}"
        );

        // Viewer RGBA update & render.
        let mut viewer = SkiaPreviewViewer::default();
        let solid_blue = [0u8, 0, 255, 255].repeat(16 * 16);
        assert!(viewer.update_rgba(16, 16, &solid_blue));
        assert!(viewer.has_image());
        assert!(!viewer.update_rgba(0, 16, &[]));
        let typo = SkiaTypography::new();
        let theme = SkiaTheme::default();
        viewer.set_fit(false);
        viewer.set_fit(true);
        viewer.draw(
            surface.canvas(),
            &typo,
            &theme,
            UiRect::new(0.0, 0.0, 128.0, 128.0),
            false,
            "Ready",
            PointerState::default(),
        );
        viewer.clear();
        assert!(!viewer.has_image());
    }
}
