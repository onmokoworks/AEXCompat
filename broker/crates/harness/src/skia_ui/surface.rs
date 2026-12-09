use glutin::config::{ConfigTemplateBuilder, GlConfig};
use glutin::context::{ContextApi, ContextAttributesBuilder, PossiblyCurrentContext};
use glutin::display::{GetGlDisplay, GlDisplay};
use glutin::prelude::*;
use glutin::surface::{Surface as GlutinSurface, SurfaceAttributesBuilder, WindowSurface};
use glutin_winit::DisplayBuilder;
use raw_window_handle::HasWindowHandle;
use skia_safe::gpu::backend_render_targets;
use skia_safe::gpu::gl::{FramebufferInfo, Interface};
use skia_safe::gpu::{DirectContext, SurfaceOrigin};
use skia_safe::{Canvas, ColorType, Surface};
use std::ffi::CString;
use std::num::NonZeroU32;
use winit::dpi::LogicalSize;
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowAttributes};

/// Owns the `winit` window, `glutin` OpenGL context/surface, and Skia GPU
/// `DirectContext` + `Surface`. Drop order is explicit so Skia GPU resources
/// are released while the GL context is still current.
pub(crate) struct SkiaGlWindow {
    surface: Option<Surface>,
    gr_context: DirectContext,
    gl_surface: GlutinSurface<WindowSurface>,
    gl_context: PossiblyCurrentContext,
    fb_info: FramebufferInfo,
    num_samples: usize,
    stencil_size: usize,
    window: Window,
}

impl SkiaGlWindow {
    pub(crate) fn create(
        event_loop: &ActiveEventLoop,
        title: &str,
        logical_width: f64,
        logical_height: f64,
    ) -> Result<Self, String> {
        let window_attrs = WindowAttributes::default()
            .with_title(title)
            .with_inner_size(LogicalSize::new(logical_width, logical_height))
            .with_min_inner_size(LogicalSize::new(900.0, 600.0));

        let template = ConfigTemplateBuilder::new()
            .with_alpha_size(8)
            .with_transparency(false);

        let display_builder = DisplayBuilder::new().with_window_attributes(Some(window_attrs));
        let (window, gl_config) = display_builder
            .build(event_loop, template, |configs| {
                configs
                    .reduce(|accum, config| {
                        let score = |cfg: &glutin::config::Config| -> (bool, bool, u8, u8) {
                            let has_stencil = cfg.stencil_size() >= 8;
                            let conservative_msaa = cfg.num_samples() <= 4;
                            (
                                has_stencil,
                                conservative_msaa,
                                cfg.num_samples(),
                                cfg.stencil_size(),
                            )
                        };
                        if score(&config) > score(&accum) {
                            config
                        } else {
                            accum
                        }
                    })
                    .expect("no compatible OpenGL pixel format found")
            })
            .map_err(|error| format!("failed to build GL display and window: {error}"))?;

        let window = window.ok_or_else(|| "winit window was not created".to_string())?;
        let raw_window_handle = window
            .window_handle()
            .map_err(|error| format!("window handle unavailable: {error}"))?
            .as_raw();

        let gl_display = gl_config.display();
        let context_attrs = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(None))
            .build(Some(raw_window_handle));
        let fallback_attrs = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::Gles(None))
            .build(Some(raw_window_handle));

        let not_current = unsafe {
            gl_display
                .create_context(&gl_config, &context_attrs)
                .or_else(|_| gl_display.create_context(&gl_config, &fallback_attrs))
                .map_err(|error| format!("failed to create OpenGL context: {error}"))?
        };

        let size = window.inner_size();
        let width = NonZeroU32::new(size.width.max(1)).unwrap();
        let height = NonZeroU32::new(size.height.max(1)).unwrap();
        let surface_attrs = SurfaceAttributesBuilder::<WindowSurface>::new().build(
            raw_window_handle,
            width,
            height,
        );
        let gl_surface = unsafe {
            gl_display
                .create_window_surface(&gl_config, &surface_attrs)
                .map_err(|error| format!("failed to create GL window surface: {error}"))?
        };

        let gl_context = not_current
            .make_current(&gl_surface)
            .map_err(|error| format!("failed to make GL context current: {error}"))?;

        gl::load_with(|symbol| {
            let Ok(cname) = CString::new(symbol) else {
                return std::ptr::null();
            };
            gl_display.get_proc_address(cname.as_c_str())
        });

        let interface = Interface::new_load_with(|symbol| {
            let Ok(cname) = CString::new(symbol) else {
                return std::ptr::null();
            };
            gl_display.get_proc_address(cname.as_c_str())
        })
        .ok_or_else(|| "failed to load Skia OpenGL interface".to_string())?;

        let mut gr_context = skia_safe::gpu::direct_contexts::make_gl(interface, None)
            .ok_or_else(|| "failed to create Skia DirectContext".to_string())?;

        let mut fboid: gl::types::GLint = 0;
        unsafe { gl::GetIntegerv(gl::FRAMEBUFFER_BINDING, &mut fboid) };
        let fb_info = FramebufferInfo {
            fboid: fboid as u32,
            format: skia_safe::gpu::gl::Format::RGBA8.into(),
            ..Default::default()
        };
        let num_samples = gl_config.num_samples() as usize;
        let stencil_size = gl_config.stencil_size() as usize;

        let surface = Self::create_skia_surface(
            &mut gr_context,
            fb_info,
            num_samples,
            stencil_size,
            size.width.max(1) as i32,
            size.height.max(1) as i32,
        )?;

        Ok(Self {
            surface: Some(surface),
            gr_context,
            gl_surface,
            gl_context,
            fb_info,
            num_samples,
            stencil_size,
            window,
        })
    }

    fn create_skia_surface(
        gr_context: &mut DirectContext,
        fb_info: FramebufferInfo,
        num_samples: usize,
        stencil_size: usize,
        width: i32,
        height: i32,
    ) -> Result<Surface, String> {
        let backend_rt = backend_render_targets::make_gl(
            (width.max(1), height.max(1)),
            num_samples,
            stencil_size,
            fb_info,
        );
        skia_safe::gpu::surfaces::wrap_backend_render_target(
            gr_context,
            &backend_rt,
            SurfaceOrigin::BottomLeft,
            ColorType::RGBA8888,
            None,
            None,
        )
        .ok_or_else(|| "failed to wrap GL framebuffer as Skia Surface".to_string())
    }

    pub(crate) fn window(&self) -> &Window {
        &self.window
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        let Some(nw) = NonZeroU32::new(width) else {
            return;
        };
        let Some(nh) = NonZeroU32::new(height) else {
            return;
        };
        self.surface.take();
        let _ = self.gr_context.flush_and_submit();
        self.gl_surface.resize(&self.gl_context, nw, nh);
        unsafe { gl::Viewport(0, 0, width as i32, height as i32) };
        if let Ok(next) = Self::create_skia_surface(
            &mut self.gr_context,
            self.fb_info,
            self.num_samples,
            self.stencil_size,
            width as i32,
            height as i32,
        ) {
            self.surface = Some(next);
        }
    }

    pub(crate) fn draw_frame(&mut self, draw: impl FnOnce(&Canvas, f32, f32, f32)) {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let scale = self.window.scale_factor().max(0.5) as f32;
        let logical_w = size.width as f32 / scale;
        let logical_h = size.height as f32 / scale;

        if let Some(surface) = self.surface.as_mut() {
            let canvas = surface.canvas();
            canvas.save();
            canvas.scale((scale, scale));
            draw(canvas, logical_w, logical_h, scale);
            canvas.restore();
            let _ = self.gr_context.flush_and_submit();
            let _ = self.gl_surface.swap_buffers(&self.gl_context);
        }
    }
}

impl Drop for SkiaGlWindow {
    fn drop(&mut self) {
        self.surface.take();
        self.gr_context.release_resources_and_abandon();
    }
}
