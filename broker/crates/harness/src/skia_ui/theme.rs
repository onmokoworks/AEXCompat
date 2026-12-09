use skia_safe::font::Edging as FontEdging;
use skia_safe::{Canvas, Color, Data, Font, FontHinting, FontMgr, Paint, Point, Typeface};

const GEN_INTERFACE_JP_TTF: &[u8] = include_bytes!("../../assets/fonts/GenInterfaceJP-Regular.ttf");

/// Dark studio palette tuned for color-critical compositing and crisp contrast.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SkiaTheme {
    pub bg_canvas: Color,
    pub bg_panel: Color,
    pub bg_elevated: Color,
    pub bg_input: Color,
    pub border_subtle: Color,
    pub border_strong: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_pressed: Color,
    pub danger: Color,
    pub danger_hover: Color,
    pub success: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub text_disabled: Color,
}

impl Default for SkiaTheme {
    fn default() -> Self {
        Self {
            bg_canvas: Color::from_rgb(15, 17, 21),
            bg_panel: Color::from_rgb(22, 25, 32),
            bg_elevated: Color::from_rgb(30, 35, 45),
            bg_input: Color::from_rgb(18, 21, 27),
            border_subtle: Color::from_rgb(43, 49, 63),
            border_strong: Color::from_rgb(63, 73, 94),
            accent: Color::from_rgb(59, 130, 246),
            accent_hover: Color::from_rgb(96, 165, 250),
            accent_pressed: Color::from_rgb(37, 99, 235),
            danger: Color::from_rgb(220, 68, 68),
            danger_hover: Color::from_rgb(239, 96, 96),
            success: Color::from_rgb(34, 197, 94),
            text_primary: Color::from_rgb(241, 245, 249),
            text_secondary: Color::from_rgb(148, 163, 184),
            text_muted: Color::from_rgb(100, 116, 139),
            text_disabled: Color::from_rgb(75, 85, 102),
        }
    }
}

/// Manages the bundled Gen Interface JP `Typeface` and crisp subpixel fonts.
pub(crate) struct SkiaTypography {
    typeface: Typeface,
    #[cfg(test)]
    bundled_loaded: bool,
}

impl SkiaTypography {
    pub(crate) fn new() -> Self {
        let mgr = FontMgr::new();
        if let Some(typeface) = mgr.new_from_data(Data::new_copy(GEN_INTERFACE_JP_TTF), None) {
            return Self {
                typeface,
                #[cfg(test)]
                bundled_loaded: true,
            };
        }
        let fallback = mgr
            .legacy_make_typeface(None, skia_safe::FontStyle::normal())
            .expect("system fallback typeface must be available");
        Self {
            typeface: fallback,
            #[cfg(test)]
            bundled_loaded: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn bundled_loaded(&self) -> bool {
        self.bundled_loaded
    }

    pub(crate) fn font(&self, size: f32) -> Font {
        let mut font = Font::from_typeface(&self.typeface, size);
        font.set_subpixel(true);
        font.set_edging(FontEdging::SubpixelAntiAlias);
        font.set_hinting(FontHinting::Slight);
        font
    }

    pub(crate) fn title(&self) -> Font {
        self.font(15.0)
    }

    pub(crate) fn body(&self) -> Font {
        self.font(13.0)
    }

    pub(crate) fn small(&self) -> Font {
        self.font(11.5)
    }

    pub(crate) fn measure_width(&self, font: &Font, text: &str) -> f32 {
        font.measure_str(text, None).0
    }

    pub(crate) fn draw_text_left(
        &self,
        canvas: &Canvas,
        font: &Font,
        text: &str,
        x: f32,
        center_y: f32,
        color: Color,
    ) {
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        paint.set_color(color);
        let (_, metrics) = font.metrics();
        let baseline = center_y - (metrics.ascent + metrics.descent) * 0.5;
        canvas.draw_str(text, Point::new(x, baseline), font, &paint);
    }

    pub(crate) fn draw_text_centered(
        &self,
        canvas: &Canvas,
        font: &Font,
        text: &str,
        center_x: f32,
        center_y: f32,
        color: Color,
    ) {
        let width = self.measure_width(font, text);
        self.draw_text_left(canvas, font, text, center_x - width * 0.5, center_y, color);
    }

    pub(crate) fn draw_text_right(
        &self,
        canvas: &Canvas,
        font: &Font,
        text: &str,
        right_x: f32,
        center_y: f32,
        color: Color,
    ) {
        let width = self.measure_width(font, text);
        self.draw_text_left(canvas, font, text, right_x - width, center_y, color);
    }
}
