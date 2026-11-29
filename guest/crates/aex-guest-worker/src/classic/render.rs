use aex_abi::x86_64_windows as abi;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

use crate::backend::{
    ExecutionTrace, GuestCensus, GuestError, SmartCheckoutDiskIdFallback, TraceWatchSpec,
    UnsupportedSuiteCall,
};
use crate::gpu_lifecycle::{GpuRenderDiagnostic, RenderBackendRequest};
use crate::pixel::FramePixelFormat;

use super::ClassicHost;
use super::abi_constants::{
    ARBITRARY_DEFAULT_HANDLE_OFFSET, ARBITRARY_REFCON_OFFSET, ARBITRARY_VALUE_HANDLE_OFFSET,
    CLEANUP_GUEST_ERROR, CMD_FRAME_SETDOWN, CMD_FRAME_SETUP, CMD_GLOBAL_SETDOWN, CMD_RENDER,
    CMD_SEQUENCE_SETDOWN, CMD_SEQUENCE_SETUP, LAYER_ORIGIN_X_OFFSET, LAYER_ORIGIN_Y_OFFSET,
    MAX_RENDER_HEIGHT, MAX_RENDER_WIDTH, OUTPUT_GUARD_BYTES, OUTPUT_GUARD_PATTERN,
    PARAM_ARBITRARY_DATA, PARAM_LAYER, populate_frame_context, read_i16, read_i32, read_u64,
    write_i32, write_rect, write_u32, write_u64,
};
use super::arbitrary::ArbitraryValue;
use super::diagnostics::{
    ClassicError, combine_failures, selector_failure, selector_guest_error, settle_global_setdown,
    settle_render_disposal,
};
use super::params::{
    AppliedParameter, ParameterValue, apply_parameter_value_for_layer, materialize_default,
    materialize_layer_world,
};
use super::session::{
    ResidentLayer, ResidentLayerResources, ResidentWorldDump, ResidentWorldLayout, SetupReport,
    resident_world_pixels, resident_world_shape,
};
#[derive(Debug, Serialize)]
pub struct RenderReport {
    pub schema_version: u32,
    pub setup: SetupReport,
    pub render_error: i32,
    pub render_mode: &'static str,
    pub gpu: GpuRenderDiagnostic,
    pub width: u32,
    pub height: u32,
    pub pixel_format: &'static str,
    pub raw_pixel_bytes: usize,
    pub raw_pixel_sha256: String,
    pub guards_intact: bool,
    pub parameter_values: Vec<AppliedParameter>,
    pub output_request: [i32; 4],
    pub output_rect: [i32; 4],
    pub input_requests: Vec<[i32; 4]>,
    pub suite_requests: Vec<String>,
    pub unsupported_suite_calls: Vec<UnsupportedSuiteCall>,
    pub dropped_unsupported_suite_calls: u64,
    /// Smart checkouts the host resolved by disk id instead of positionally.
    /// AE and the minihost resolve `PF_CHECKOUT_LAYER` positionally only, so
    /// every entry here is a host-side substitution rather than observed AE
    /// behavior; an empty list means no render on this engine has used such a
    /// substitution yet. Entries are deduplicated on
    /// `(requested_index, resolved_slot)` with a running `call_count`, and the
    /// engine never clears them between resident frames, so a per-frame
    /// report carries the cumulative total for the engine's lifetime, the
    /// same convention as `unsupported_suite_calls`.
    pub smart_checkout_disk_id_fallbacks: Vec<SmartCheckoutDiskIdFallback>,
    /// `PF_Arbitrary_DISPOSE_FUNC` failures from releasing this render's
    /// arbitrary value copies, one message per failed slot. AE ignores the
    /// arbitrary callback's return code and the minihost
    /// `ArbitraryValuesScope` only counts a failed DISPOSE
    /// (`arbitrary.invalid_operations`), so the render result stands and the
    /// failures are recorded next to it instead of replacing it; an empty
    /// list means every copy was released cleanly.
    pub arbitrary_dispose_failures: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub census: Option<GuestCensus>,
    pub argb8: Vec<u8>,
    #[serde(skip)]
    pub raw_pixels: Vec<u8>,
    #[serde(skip)]
    pub raw_input_pixels: Vec<u8>,
    #[serde(skip)]
    pub raw_input_layout: Option<ResidentWorldLayout>,
    #[serde(skip)]
    pub raw_input_format: Option<FramePixelFormat>,
    #[serde(skip)]
    pub raw_secondary_layers: Vec<ResidentWorldDump>,
}

#[derive(Clone)]
pub(super) struct FrameResources {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) format: FramePixelFormat,
    pub(super) input_format: FramePixelFormat,
    pub(super) pixel_bytes: usize,
    pub(super) input_alloc_bytes: usize,
    pub(super) input_param: u64,
    pub(super) params: u64,
    pub(super) output_world: u64,
    pub(super) input_pixels: u64,
    pub(super) output_guard_base: u64,
    pub(super) output_pixels: u64,
    pub(super) parameter_definitions: Vec<u64>,
    pub(super) secondary_layers: Vec<ResidentLayerResources>,
}

impl ClassicHost {
    pub fn render_default_2x2(&mut self) -> Result<RenderReport, ClassicError> {
        self.render_default_2x2_format(FramePixelFormat::Argb8)
    }

    pub fn render_default_2x2_format(
        &mut self,
        format: FramePixelFormat,
    ) -> Result<RenderReport, ClassicError> {
        self.render_default_2x2_format_with_backend(format, RenderBackendRequest::Cpu)
    }

    pub fn render_default_2x2_format_with_backend(
        &mut self,
        format: FramePixelFormat,
        backend: RenderBackendRequest,
    ) -> Result<RenderReport, ClassicError> {
        let rgba8 = [
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let pixels = format
            .promote_rgba8(&rgba8)
            .map_err(|error| ClassicError::Input(error.to_string()))?;
        self.render_pixels_with_backend(2, 2, format, &pixels, &[], backend)
    }

    pub fn render_argb8(
        &mut self,
        width: u32,
        height: u32,
        input_argb8: &[u8],
        parameter_values: &[ParameterValue],
    ) -> Result<RenderReport, ClassicError> {
        self.render_pixels(
            width,
            height,
            FramePixelFormat::Argb8,
            input_argb8,
            parameter_values,
        )
    }

    pub fn render_pixels(
        &mut self,
        width: u32,
        height: u32,
        format: FramePixelFormat,
        input_pixels: &[u8],
        parameter_values: &[ParameterValue],
    ) -> Result<RenderReport, ClassicError> {
        self.render_pixels_with_backend(
            width,
            height,
            format,
            input_pixels,
            parameter_values,
            RenderBackendRequest::Cpu,
        )
    }

    pub fn render_pixels_with_backend(
        &mut self,
        width: u32,
        height: u32,
        format: FramePixelFormat,
        input_pixels: &[u8],
        parameter_values: &[ParameterValue],
        backend: RenderBackendRequest,
    ) -> Result<RenderReport, ClassicError> {
        self.render_pixels_with_request(
            width,
            height,
            format,
            input_pixels,
            parameter_values,
            [0, 0, width as i32, height as i32],
            false,
            false,
            backend,
        )
        .map(|(report, _)| report)
    }

    pub fn render_argb8_census(
        &mut self,
        width: u32,
        height: u32,
        input_argb8: &[u8],
        parameter_values: &[ParameterValue],
    ) -> Result<RenderReport, ClassicError> {
        self.render_pixels_census(
            width,
            height,
            FramePixelFormat::Argb8,
            input_argb8,
            parameter_values,
        )
    }

    pub fn render_pixels_census(
        &mut self,
        width: u32,
        height: u32,
        format: FramePixelFormat,
        input_pixels: &[u8],
        parameter_values: &[ParameterValue],
    ) -> Result<RenderReport, ClassicError> {
        self.render_pixels_with_request(
            width,
            height,
            format,
            input_pixels,
            parameter_values,
            [0, 0, width as i32, height as i32],
            true,
            false,
            RenderBackendRequest::Cpu,
        )
        .map(|(report, _)| report)
    }

    pub fn render_argb8_region(
        &mut self,
        width: u32,
        height: u32,
        input_argb8: &[u8],
        parameter_values: &[ParameterValue],
        output_request: [i32; 4],
    ) -> Result<RenderReport, ClassicError> {
        self.render_pixels_region(
            width,
            height,
            FramePixelFormat::Argb8,
            input_argb8,
            parameter_values,
            output_request,
        )
    }

    pub fn render_pixels_region(
        &mut self,
        width: u32,
        height: u32,
        format: FramePixelFormat,
        input_pixels: &[u8],
        parameter_values: &[ParameterValue],
        output_request: [i32; 4],
    ) -> Result<RenderReport, ClassicError> {
        self.render_pixels_with_request(
            width,
            height,
            format,
            input_pixels,
            parameter_values,
            output_request,
            false,
            false,
            RenderBackendRequest::Cpu,
        )
        .map(|(report, _)| report)
    }

    pub fn render_argb8_trace(
        &mut self,
        width: u32,
        height: u32,
        input_argb8: &[u8],
        parameter_values: &[ParameterValue],
    ) -> Result<(RenderReport, Vec<ExecutionTrace>), ClassicError> {
        self.render_pixels_trace(
            width,
            height,
            FramePixelFormat::Argb8,
            input_argb8,
            parameter_values,
        )
    }

    pub fn render_pixels_trace(
        &mut self,
        width: u32,
        height: u32,
        format: FramePixelFormat,
        input_pixels: &[u8],
        parameter_values: &[ParameterValue],
    ) -> Result<(RenderReport, Vec<ExecutionTrace>), ClassicError> {
        // The engine keeps trace configuration between renders, so a plain
        // trace resets whatever an earlier watched render configured: it is
        // always a full capture with no watches.
        self.configure_trace(Vec::new(), None);
        self.render_pixels_with_request(
            width,
            height,
            format,
            input_pixels,
            parameter_values,
            [0, 0, width as i32, height as i32],
            false,
            true,
            RenderBackendRequest::Cpu,
        )
    }

    pub fn render_argb8_trace_with_watches(
        &mut self,
        width: u32,
        height: u32,
        input_argb8: &[u8],
        parameter_values: &[ParameterValue],
        watches: Vec<TraceWatchSpec>,
        output_pixel: Option<[u32; 2]>,
    ) -> Result<(RenderReport, Vec<ExecutionTrace>), ClassicError> {
        self.render_pixels_trace_with_watches(
            width,
            height,
            FramePixelFormat::Argb8,
            input_argb8,
            parameter_values,
            watches,
            output_pixel,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_pixels_trace_with_watches(
        &mut self,
        width: u32,
        height: u32,
        format: FramePixelFormat,
        input_pixels: &[u8],
        parameter_values: &[ParameterValue],
        watches: Vec<TraceWatchSpec>,
        output_pixel: Option<[u32; 2]>,
    ) -> Result<(RenderReport, Vec<ExecutionTrace>), ClassicError> {
        self.configure_trace(watches, output_pixel);
        self.render_pixels_with_request(
            width,
            height,
            format,
            input_pixels,
            parameter_values,
            [0, 0, width as i32, height as i32],
            false,
            true,
            RenderBackendRequest::Cpu,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_pixels_with_request(
        &mut self,
        width: u32,
        height: u32,
        format: FramePixelFormat,
        input_pixels: &[u8],
        parameter_values: &[ParameterValue],
        output_request: [i32; 4],
        census_enabled: bool,
        trace_enabled: bool,
        backend: RenderBackendRequest,
    ) -> Result<(RenderReport, Vec<ExecutionTrace>), ClassicError> {
        // A standalone image render is one frame at t=0, not an empty timeline.
        // Resident/fixture callers provide their own explicit frame context.
        self.write_frame_context(width, height, 0, 1, 1, 1)?;
        self.render_pixels_with_request_mode(
            width,
            height,
            format,
            None,
            input_pixels,
            parameter_values,
            output_request,
            census_enabled,
            trace_enabled,
            false,
            backend,
            &[],
            None,
            false,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_pixels_with_request_mode(
        &mut self,
        width: u32,
        height: u32,
        format: FramePixelFormat,
        input_format: Option<FramePixelFormat>,
        input_pixels: &[u8],
        parameter_values: &[ParameterValue],
        output_request: [i32; 4],
        census_enabled: bool,
        trace_enabled: bool,
        persistent_sequence: bool,
        backend: RenderBackendRequest,
        secondary_layers: &[ResidentLayer<'_>],
        smart_override: Option<bool>,
        compact_report: bool,
        primary_layout: Option<ResidentWorldLayout>,
    ) -> Result<(RenderReport, Vec<ExecutionTrace>), ClassicError> {
        let result = self.render_pixels_with_request_mode_body(
            width,
            height,
            format,
            input_format,
            input_pixels,
            parameter_values,
            output_request,
            census_enabled,
            trace_enabled,
            persistent_sequence,
            backend,
            secondary_layers,
            smart_override,
            compact_report,
            primary_layout,
        );
        // The arbitrary value copies live exactly as long as this render, the
        // minihost ArbitraryValuesScope: dispose them on every exit path. A
        // DISPOSE failure never discards a finished render; it is recorded on
        // the report, or appended to the render's own error.
        let failures = self.dispose_arbitrary_values();
        settle_render_disposal(result, failures, |(report, _), failures| {
            report.arbitrary_dispose_failures = failures;
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn render_pixels_with_request_mode_body(
        &mut self,
        width: u32,
        height: u32,
        format: FramePixelFormat,
        input_format: Option<FramePixelFormat>,
        input_pixels: &[u8],
        parameter_values: &[ParameterValue],
        output_request: [i32; 4],
        census_enabled: bool,
        trace_enabled: bool,
        persistent_sequence: bool,
        backend: RenderBackendRequest,
        secondary_layers: &[ResidentLayer<'_>],
        smart_override: Option<bool>,
        compact_report: bool,
        primary_layout: Option<ResidentWorldLayout>,
    ) -> Result<(RenderReport, Vec<ExecutionTrace>), ClassicError> {
        let geometry = crate::geometry::SESSION.get();
        let output_request = geometry.and_then(|g| g.request).unwrap_or(output_request);
        let pad = geometry.map_or(0, |g| g.pad);
        let primary_layout = if let Some(g) = geometry {
            if primary_layout.is_some() && (g.pad != 0 || g.extent.is_some()) {
                return Err(ClassicError::Input(
                    "geometry cannot override fixture layout".into(),
                ));
            }
            primary_layout.or(Some(ResidentWorldLayout {
                rowbytes: input_format
                    .unwrap_or(format)
                    .rowbytes(width)
                    .map_err(|e| ClassicError::Input(e.to_string()))?
                    + pad,
                padding_byte: 0xa5,
                origin_x: g.checkout.map_or(0, |r| r[0]),
                origin_y: g.checkout.map_or(0, |r| r[1]),
                extent: if g.crop {
                    [0, 0, width as i32, height as i32]
                } else {
                    g.extent.unwrap_or([0, 0, width as i32, height as i32])
                },
            }))
        } else {
            primary_layout
        };
        self.last_gpu_diagnostic = GpuRenderDiagnostic::pending(backend);
        if width == 0 || height == 0 || width > MAX_RENDER_WIDTH || height > MAX_RENDER_HEIGHT {
            return Err(ClassicError::Input(format!(
                "dimensions must be within 1x1..={MAX_RENDER_WIDTH}x{MAX_RENDER_HEIGHT}, got {width}x{height}"
            )));
        }
        if (!geometry.is_some_and(|g| g.negotiate)
            && (output_request[0] < 0
                || output_request[1] < 0
                || output_request[2] > width as i32
                || output_request[3] > height as i32))
            || output_request[0] >= output_request[2]
            || output_request[1] >= output_request[3]
        {
            return Err(ClassicError::Input(format!(
                "output request must be a non-empty rectangle inside {width}x{height}, got {output_request:?}"
            )));
        }
        let input_format = input_format.unwrap_or(format);
        let rowbytes = format
            .rowbytes(width)
            .map_err(|error| ClassicError::Input(error.to_string()))?;
        let rowbytes = rowbytes + pad;
        let pixel_bytes = rowbytes as usize * height as usize;
        let (input_layout, input_alloc_bytes) =
            resident_world_shape(input_format, width, height, primary_layout)?;
        input_format
            .validate_bytes(width, height, input_pixels)
            .map_err(|error| ClassicError::Input(error.to_string()))?;
        let setup = self.setup()?;
        if !format.advertised_by(setup.out_flags, setup.out_flags2)
            || !input_format.advertised_by(setup.out_flags, setup.out_flags2)
        {
            return Err(ClassicError::Input(format!(
                "AEX did not advertise support for output {} or input {} pixel depth",
                format.name(),
                input_format.name()
            )));
        }
        let smart_capable = setup.out_flags2 & (1 << 10) != 0;
        let smart_render = smart_override.unwrap_or(smart_capable);
        if smart_render && !smart_capable {
            return Err(ClassicError::Input(
                "fixture requested Smart Render but the AEX did not advertise it".into(),
            ));
        }
        if backend.is_gpu() && !smart_render {
            return Err(ClassicError::Input(
                "OpenCL GPU rendering requires Smart Render support".into(),
            ));
        }
        if backend.is_gpu() && format != FramePixelFormat::Argb32f {
            return Err(ClassicError::Input(
                "OpenCL GPU rendering requires argb32f pixel transport".into(),
            ));
        }
        if census_enabled && !smart_render {
            return Err(ClassicError::Input(
                "guest census currently requires Smart Render support".into(),
            ));
        }
        let captured_params = self.engine.parameters().to_vec();
        for requested in parameter_values {
            if let Some(slot) = requested.slot {
                if slot == 0 || slot > captured_params.len() {
                    return Err(ClassicError::Input(format!(
                        "AEX did not declare parameter slot #{slot}"
                    )));
                }
            } else {
                let matches = captured_params
                    .iter()
                    .filter(|captured| captured.name == requested.name)
                    .count();
                if matches == 0 {
                    return Err(ClassicError::Input(format!(
                        "AEX did not declare a supported parameter named {:?}",
                        requested.name
                    )));
                }
                if matches > 1 {
                    return Err(ClassicError::Input(format!(
                        "parameter name {:?} is ambiguous; use Name@slot=value",
                        requested.name
                    )));
                }
            }
        }
        let mut applied_values = Vec::with_capacity(parameter_values.len());
        let mut applied_requests = BTreeSet::new();
        let resources = self.ensure_frame_resources(
            width,
            height,
            format,
            input_format,
            pixel_bytes,
            captured_params.len(),
            secondary_layers,
            primary_layout,
        )?;
        let input_param = resources.input_param;
        let params = resources.params;
        let output_world = resources.output_world;
        let guest_input_pixels = resources.input_pixels;
        let output_pixels = resources.output_pixels;
        if let Some([x, y]) = self.trace_output_pixel {
            if x >= width || y >= height {
                return Err(ClassicError::Input(format!(
                    "watch output pixel ({x},{y}) is outside {width}x{height}"
                )));
            }
            let row_offset = u64::from(y) * u64::from(rowbytes);
            self.engine.add_trace_watch(TraceWatchSpec {
                id: format!("output-pixel-{x}-{y}"),
                function_rva: None,
                instruction_rva: None,
                absolute_address: Some(
                    output_pixels + row_offset + u64::from(x) * format.bytes_per_pixel() as u64,
                ),
                register: "absolute",
                dereference_offset: None,
                dereference_offsets: Vec::new(),
                size: format.bytes_per_pixel(),
                occurrence: None,
                image_coordinate: Some([x, y]),
                image_row_offset: Some(row_offset),
                image_format: Some(format.name()),
            });
        }

        let mut input_world = vec![0u8; abi::PF_LAYER_DEF_SIZE];
        write_i32(
            &mut input_world,
            abi::LAYER_WORLD_FLAGS_OFFSET,
            input_format.world_flags(),
        );
        write_u64(&mut input_world, abi::LAYER_DATA_OFFSET, guest_input_pixels);
        write_i32(
            &mut input_world,
            abi::LAYER_ROWBYTES_OFFSET,
            input_layout.rowbytes as i32,
        );
        write_i32(&mut input_world, abi::LAYER_WIDTH_OFFSET, width as i32);
        write_i32(&mut input_world, abi::LAYER_HEIGHT_OFFSET, height as i32);
        for (index, value) in input_layout.extent.into_iter().enumerate() {
            write_i32(
                &mut input_world,
                abi::LAYER_EXTENT_HINT_OFFSET + index * 4,
                value,
            );
        }
        write_i32(
            &mut input_world,
            LAYER_ORIGIN_X_OFFSET,
            input_layout.origin_x,
        );
        write_i32(
            &mut input_world,
            LAYER_ORIGIN_Y_OFFSET,
            input_layout.origin_y,
        );
        write_i32(&mut input_world, abi::LAYER_PIX_ASPECT_RATIO_OFFSET, 1);
        write_u32(&mut input_world, abi::LAYER_PIX_ASPECT_RATIO_OFFSET + 4, 1);
        crate::geometry::world(&mut input_world);
        let mut input_definition = vec![0u8; abi::PF_PARAM_DEF_SIZE];
        input_definition[abi::PARAM_U_OFFSET..abi::PARAM_U_OFFSET + abi::PF_LAYER_DEF_SIZE]
            .copy_from_slice(&input_world);
        self.engine.write(input_param, &input_definition)?;
        let prepared_input =
            resident_world_pixels(input_pixels, input_format, width, height, input_layout)?;
        self.engine.write(guest_input_pixels, &prepared_input)?;
        for (layer, allocated) in secondary_layers.iter().zip(&resources.secondary_layers) {
            let prepared = resident_world_pixels(
                layer.pixels,
                layer.format,
                layer.width,
                layer.height,
                allocated.layout,
            )?;
            self.engine.write(allocated.pixels, &prepared)?;
        }
        let output_guard = vec![OUTPUT_GUARD_PATTERN; OUTPUT_GUARD_BYTES];
        self.engine
            .write(resources.output_guard_base, &output_guard)?;
        self.engine
            .write(output_pixels + pixel_bytes as u64, &output_guard)?;
        // A resident frame must not inherit pixels the previous frame left in
        // a partially written result region.
        self.engine.write(output_pixels, &vec![0u8; pixel_bytes])?;
        self.engine.write_u64(params, input_param)?;
        let mut resident_world_formats = vec![
            (
                input_param + abi::PARAM_U_OFFSET as u64,
                input_format.pf_pixel_format(),
            ),
            (output_world, format.pf_pixel_format()),
        ];
        for (index, captured) in captured_params.into_iter().enumerate() {
            let mut definition = captured.bytes;
            materialize_default(&mut definition, captured.param_type, width, height)
                .map_err(ClassicError::Input)?;
            if captured.param_type == PARAM_ARBITRARY_DATA {
                let union = abi::PARAM_U_OFFSET;
                let default = read_u64(&definition, union + ARBITRARY_DEFAULT_HANDLE_OFFSET);
                // PF_ADD_ARBITRARY2 leaves the value null when there is no
                // default; otherwise the value is a private COPY of it, never
                // the default handle itself (minihost initialize_arbitrary_values).
                if default != 0 {
                    let id = read_i16(&definition, union + abi::ARBITRARY_ID_OFFSET);
                    let refcon = read_u64(&definition, union + ARBITRARY_REFCON_OFFSET);
                    let handle = self.copy_arbitrary_default(id, refcon, default)?;
                    write_u64(
                        &mut definition,
                        union + ARBITRARY_VALUE_HANDLE_OFFSET,
                        handle,
                    );
                    self.arbitrary_values.push(ArbitraryValue {
                        id,
                        refcon,
                        handle,
                        definition: resources.parameter_definitions[index],
                    });
                }
            }
            if let Some(layer) = resources
                .secondary_layers
                .iter()
                .find(|layer| layer.slot == index + 1)
            {
                let mut layer_world = vec![0u8; abi::PF_LAYER_DEF_SIZE];
                write_i32(
                    &mut layer_world,
                    abi::LAYER_WORLD_FLAGS_OFFSET,
                    layer.format.world_flags(),
                );
                write_u64(&mut layer_world, abi::LAYER_DATA_OFFSET, layer.pixels);
                write_i32(
                    &mut layer_world,
                    abi::LAYER_ROWBYTES_OFFSET,
                    layer.layout.rowbytes as i32,
                );
                write_i32(
                    &mut layer_world,
                    abi::LAYER_WIDTH_OFFSET,
                    layer.width as i32,
                );
                write_i32(
                    &mut layer_world,
                    abi::LAYER_HEIGHT_OFFSET,
                    layer.height as i32,
                );
                for (index, value) in layer.layout.extent.into_iter().enumerate() {
                    write_i32(
                        &mut layer_world,
                        abi::LAYER_EXTENT_HINT_OFFSET + index * 4,
                        value,
                    );
                }
                write_i32(
                    &mut layer_world,
                    LAYER_ORIGIN_X_OFFSET,
                    layer.layout.origin_x,
                );
                write_i32(
                    &mut layer_world,
                    LAYER_ORIGIN_Y_OFFSET,
                    layer.layout.origin_y,
                );
                write_i32(&mut layer_world, abi::LAYER_PIX_ASPECT_RATIO_OFFSET, 1);
                write_u32(&mut layer_world, abi::LAYER_PIX_ASPECT_RATIO_OFFSET + 4, 1);
                if captured.param_type != PARAM_LAYER {
                    return Err(ClassicError::Input(format!(
                        "secondary layer slot {} is not a layer parameter",
                        index + 1
                    )));
                }
                definition[abi::PARAM_U_OFFSET..abi::PARAM_U_OFFSET + abi::PF_LAYER_DEF_SIZE]
                    .copy_from_slice(&layer_world);
                resident_world_formats.push((
                    resources.parameter_definitions[index] + abi::PARAM_U_OFFSET as u64,
                    layer.format.pf_pixel_format(),
                ));
            } else if smart_render {
                materialize_layer_world(&mut definition, captured.param_type, &input_world);
            }
            if let Some((request_index, requested)) =
                parameter_values
                    .iter()
                    .enumerate()
                    .find(|(request_index, requested)| {
                        !applied_requests.contains(request_index)
                            && requested
                                .slot
                                .map_or(requested.name == captured.name, |slot| slot == index + 1)
                    })
            {
                apply_parameter_value_for_layer(
                    &mut definition,
                    captured.param_type,
                    requested,
                    width,
                    height,
                )?;
                applied_requests.insert(request_index);
                applied_values.push(AppliedParameter {
                    slot: index + 1,
                    name: captured.name.clone(),
                    value: requested.value,
                    color: requested.color,
                    point: requested.point,
                    angle: requested.angle,
                    point3d: requested.point3d,
                });
            }
            let parameter = resources.parameter_definitions[index];
            self.engine.write(parameter, &definition)?;
            self.engine
                .write_u64(params + ((index + 1) * abi::POINTER_SIZE) as u64, parameter)?;
        }
        self.engine
            .configure_parameter_definitions(input_param, resources.parameter_definitions)?;
        if applied_requests.len() != parameter_values.len() {
            return Err(ClassicError::Input(format!(
                "parameter application count mismatch: requested {}, applied {}",
                parameter_values.len(),
                applied_values.len()
            )));
        }

        let mut world = vec![0u8; abi::PF_LAYER_DEF_SIZE];
        write_i32(
            &mut world,
            abi::LAYER_WORLD_FLAGS_OFFSET,
            format.world_flags(),
        );
        write_u64(&mut world, abi::LAYER_DATA_OFFSET, output_pixels);
        write_i32(&mut world, abi::LAYER_ROWBYTES_OFFSET, rowbytes as i32);
        write_i32(&mut world, abi::LAYER_WIDTH_OFFSET, width as i32);
        write_i32(&mut world, abi::LAYER_HEIGHT_OFFSET, height as i32);
        write_rect(&mut world, abi::LAYER_EXTENT_HINT_OFFSET, width, height);
        write_i32(&mut world, abi::LAYER_PIX_ASPECT_RATIO_OFFSET, 1);
        write_u32(&mut world, abi::LAYER_PIX_ASPECT_RATIO_OFFSET + 4, 1);
        crate::geometry::world(&mut world);
        self.expected_output_header = Some(world.clone());
        self.engine.write(output_world, &world)?;
        self.engine
            .configure_resident_world_formats(&resident_world_formats);
        self.engine
            .configure_render_pixel_format(format.pf_pixel_format());
        let mut input_data = vec![0u8; abi::PF_IN_DATA_SIZE];
        self.engine.read(self.input, &mut input_data)?;
        write_i32(&mut input_data, abi::IN_WIDTH_OFFSET, width as i32);
        write_i32(&mut input_data, abi::IN_HEIGHT_OFFSET, height as i32);
        write_rect(&mut input_data, abi::IN_EXTENT_HINT_OFFSET, width, height);
        crate::geometry::input(&mut input_data);
        self.engine.write(self.input, &input_data)?;
        let mut traces = Vec::new();
        if !self.sequence_active {
            let (sequence_setup_result, trace) = self.call_with_optional_trace(
                "SEQUENCE_SETUP",
                [CMD_SEQUENCE_SETUP, self.input, self.output, 0, 0, 0],
                trace_enabled,
            )?;
            traces.extend(trace);
            let sequence_setup_error = sequence_setup_result as i32;
            if sequence_setup_error != 0 {
                return Err(ClassicError::Selector {
                    selector: "SEQUENCE_SETUP",
                    error: sequence_setup_error,
                });
            }
            let sequence_data = self.read_output_pointer(abi::OUT_SEQUENCE_DATA_OFFSET)?;
            self.write_input_pointer(abi::IN_SEQUENCE_DATA_OFFSET, sequence_data)?;
            self.sequence_active = true;
        }

        let (frame_setup_result, trace) = self.call_with_optional_trace(
            "FRAME_SETUP",
            [
                CMD_FRAME_SETUP,
                self.input,
                self.output,
                params,
                output_world,
                0,
            ],
            trace_enabled,
        )?;
        traces.extend(trace);
        let frame_setup_error = frame_setup_result as i32;
        if frame_setup_error != 0 {
            if !persistent_sequence {
                let _ = self.end_sequence(false);
            }
            return Err(ClassicError::Selector {
                selector: "FRAME_SETUP",
                error: frame_setup_error,
            });
        }
        let frame_execution = (|| {
            let frame_data = self.read_output_pointer(abi::OUT_FRAME_DATA_OFFSET)?;
            self.write_input_pointer(abi::IN_FRAME_DATA_OFFSET, frame_data)?;
            if smart_render {
                self.render_smart(
                    params,
                    input_param,
                    output_world,
                    width,
                    height,
                    format,
                    output_request,
                    census_enabled,
                    trace_enabled,
                    backend,
                )
            } else {
                if output_request != [0, 0, width as i32, height as i32] {
                    return Err(ClassicError::Input(
                        "region rendering requires Smart Render support".into(),
                    ));
                }
                let (return_value, trace) = self.call_with_optional_trace(
                    "RENDER",
                    [CMD_RENDER, self.input, self.output, params, output_world, 0],
                    trace_enabled,
                )?;
                let render_error = return_value as i32;
                self.last_gpu_diagnostic = GpuRenderDiagnostic::classic_cpu(render_error);
                Ok((render_error, None, trace.into_iter().collect()))
            }
        })();
        let frame_setdown = self.call_with_optional_trace(
            "FRAME_SETDOWN",
            [
                CMD_FRAME_SETDOWN,
                self.input,
                self.output,
                params,
                output_world,
                0,
            ],
            trace_enabled,
        );
        let (mut frame_setdown_error, mut frame_setdown_failure) = match frame_setdown {
            Ok((result, trace)) => {
                traces.extend(trace);
                let error = result as i32;
                (error, selector_failure("FRAME_SETDOWN", error))
            }
            Err(error) => (CLEANUP_GUEST_ERROR, Some(error)),
        };
        if let Err(source) = self.write_input_pointer(abi::IN_FRAME_DATA_OFFSET, 0) {
            if frame_setdown_failure.is_none() {
                frame_setdown_error = CLEANUP_GUEST_ERROR;
                frame_setdown_failure = Some(ClassicError::SelectorGuest {
                    selector: "FRAME_SETDOWN",
                    source,
                });
            }
        }
        if persistent_sequence && self.resident_frame_setdown_error == 0 && frame_setdown_error != 0
        {
            self.resident_frame_setdown_error = frame_setdown_error;
        }
        let (render_error, census, render_traces) = match frame_execution {
            Ok(result) => result,
            Err(error) => {
                if !persistent_sequence {
                    let _ = self.end_sequence(false);
                }
                return Err(error);
            }
        };
        traces.extend(render_traces);
        let mut failure = selector_failure("RENDER", render_error).or(frame_setdown_failure);
        if !persistent_sequence {
            let sequence_setdown = self.call_with_optional_trace(
                "SEQUENCE_SETDOWN",
                [CMD_SEQUENCE_SETDOWN, self.input, self.output, 0, 0, 0],
                trace_enabled,
            );
            match sequence_setdown {
                Ok((result, trace)) => {
                    traces.extend(trace);
                    let error = result as i32;
                    if failure.is_none() {
                        failure = selector_failure("SEQUENCE_SETDOWN", error);
                    }
                }
                Err(error) if failure.is_none() => failure = Some(error),
                Err(_) => {}
            }
            self.sequence_active = false;
            if let Err(source) = self.write_input_pointer(abi::IN_SEQUENCE_DATA_OFFSET, 0) {
                if failure.is_none() {
                    failure = Some(ClassicError::SelectorGuest {
                        selector: "SEQUENCE_SETDOWN",
                        source,
                    });
                }
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        let mut output_header = vec![0; abi::PF_LAYER_DEF_SIZE];
        self.engine.read(output_world, &mut output_header)?;
        let expected = self
            .expected_output_header
            .as_ref()
            .ok_or_else(|| ClassicError::Input("missing host output allocation".into()))?;
        for (offset, size) in [
            (abi::LAYER_DATA_OFFSET, abi::LAYER_DATA_SIZE),
            (abi::LAYER_WIDTH_OFFSET, abi::LAYER_WIDTH_SIZE),
            (abi::LAYER_HEIGHT_OFFSET, abi::LAYER_HEIGHT_SIZE),
            (abi::LAYER_ROWBYTES_OFFSET, abi::LAYER_ROWBYTES_SIZE),
            (LAYER_ORIGIN_X_OFFSET, 4),
            (LAYER_ORIGIN_Y_OFFSET, 4),
        ] {
            if output_header[offset..offset + size] != expected[offset..offset + size] {
                return Err(ClassicError::Input(
                    "guest changed host output allocation metadata".into(),
                ));
            }
        }
        let output_pixels = read_u64(expected, abi::LAYER_DATA_OFFSET);
        let out_width = read_i32(&output_header, abi::LAYER_WIDTH_OFFSET) as u32;
        let out_height = read_i32(&output_header, abi::LAYER_HEIGHT_OFFSET) as u32;
        let rowbytes = read_i32(&output_header, abi::LAYER_ROWBYTES_OFFSET) as usize;
        let packed_rowbytes = out_width as usize * format.bytes_per_pixel();
        let pixel_bytes = rowbytes * out_height as usize;
        let ox = read_i32(&output_header, LAYER_ORIGIN_X_OFFSET);
        let oy = read_i32(&output_header, LAYER_ORIGIN_Y_OFFSET);
        let output_rect = [ox, oy, ox + out_width as i32, oy + out_height as i32];
        let mut leading_guard = vec![0u8; OUTPUT_GUARD_BYTES];
        let mut trailing_guard = vec![0u8; OUTPUT_GUARD_BYTES];
        self.engine.read(
            output_pixels - OUTPUT_GUARD_BYTES as u64,
            &mut leading_guard,
        )?;
        self.engine
            .read(output_pixels + pixel_bytes as u64, &mut trailing_guard)?;
        if leading_guard
            .iter()
            .chain(&trailing_guard)
            .any(|byte| *byte != OUTPUT_GUARD_PATTERN)
        {
            return Err(ClassicError::Input(
                "guest render corrupted an output pixel guard".into(),
            ));
        }
        let mut raw_pixels = vec![0u8; pixel_bytes];
        self.engine.read(output_pixels, &mut raw_pixels)?;
        if pad != 0 && out_height > 0 {
            raw_pixels = raw_pixels
                .chunks_exact(rowbytes as usize)
                .flat_map(|row| row[..packed_rowbytes].iter().copied())
                .collect();
        }
        let mut raw_input_pixels = if compact_report {
            Vec::new()
        } else {
            vec![0u8; input_alloc_bytes]
        };
        if !compact_report {
            self.engine
                .read(guest_input_pixels, &mut raw_input_pixels)?;
        }
        let mut raw_secondary_layers = Vec::with_capacity(if compact_report {
            0
        } else {
            resources.secondary_layers.len()
        });
        for layer in resources
            .secondary_layers
            .iter()
            .filter(|_| !compact_report)
        {
            let layer_bytes = layer.layout.rowbytes as usize * layer.height as usize;
            let mut pixels = vec![0u8; layer_bytes];
            self.engine.read(layer.pixels, &mut pixels)?;
            raw_secondary_layers.push(ResidentWorldDump {
                slot: layer.slot,
                width: layer.width,
                height: layer.height,
                raw_pixels: pixels,
                format: layer.format,
                layout: layer.layout,
            });
        }
        let argb8 = if compact_report {
            Vec::new()
        } else {
            format
                .to_argb8_preview(&raw_pixels)
                .map_err(|error| ClassicError::Input(error.to_string()))?
        };
        let raw_pixel_sha256 = format!("{:x}", Sha256::digest(&raw_pixels));
        Ok((
            RenderReport {
                schema_version: 1,
                setup,
                render_error,
                render_mode: if output_request != [0, 0, width as i32, height as i32] {
                    if backend.is_gpu() {
                        "smart-opencl-region"
                    } else {
                        "smart-cpu-region"
                    }
                } else if backend.is_gpu() {
                    "smart-opencl"
                } else if smart_render {
                    "smart-cpu"
                } else {
                    "classic"
                },
                gpu: self.last_gpu_diagnostic.clone(),
                width,
                height,
                pixel_format: format.name(),
                raw_pixel_bytes: raw_pixels.len(),
                raw_pixel_sha256,
                guards_intact: true,
                parameter_values: applied_values,
                output_request,
                output_rect,
                input_requests: self.engine.pre_checkout_requests().to_vec(),
                suite_requests: self.engine.suite_requests().to_vec(),
                unsupported_suite_calls: self.engine.unsupported_suite_calls().to_vec(),
                dropped_unsupported_suite_calls: self.engine.dropped_unsupported_suite_calls(),
                smart_checkout_disk_id_fallbacks: self
                    .engine
                    .smart_checkout_disk_id_fallbacks()
                    .to_vec(),
                arbitrary_dispose_failures: Vec::new(),
                census,
                argb8,
                raw_pixels,
                raw_input_pixels,
                raw_input_layout: (!compact_report).then_some(input_layout),
                raw_input_format: (!compact_report).then_some(input_format),
                raw_secondary_layers,
            },
            traces,
        ))
    }

    pub(super) fn ensure_frame_resources(
        &mut self,
        width: u32,
        height: u32,
        format: FramePixelFormat,
        input_format: FramePixelFormat,
        pixel_bytes: usize,
        parameter_count: usize,
        secondary_layers: &[ResidentLayer<'_>],
        primary_layout: Option<ResidentWorldLayout>,
    ) -> Result<FrameResources, ClassicError> {
        let (_, input_alloc_bytes) =
            resident_world_shape(input_format, width, height, primary_layout)?;
        if let Some(resources) = &self.frame_resources {
            if resources.width != width
                || resources.height != height
                || resources.format != format
                || resources.input_format != input_format
                || resources.pixel_bytes != pixel_bytes
                || resources.input_alloc_bytes != input_alloc_bytes
                || resources.parameter_definitions.len() != parameter_count
                || resources.secondary_layers.len() != secondary_layers.len()
                || resources.secondary_layers.iter().zip(secondary_layers).any(
                    |(allocated, requested)| {
                        allocated.slot != requested.slot
                            || allocated.width != requested.width
                            || allocated.height != requested.height
                            || allocated.format != requested.format
                            || resident_world_shape(
                                requested.format,
                                requested.width,
                                requested.height,
                                requested.layout,
                            )
                            .map_or(true, |(layout, _)| {
                                allocated.layout.rowbytes != layout.rowbytes
                                    || allocated.layout.origin_x != layout.origin_x
                                    || allocated.layout.origin_y != layout.origin_y
                                    || allocated.layout.extent != layout.extent
                                    || allocated.layout.padding_byte != layout.padding_byte
                            })
                    },
                )
            {
                return Err(ClassicError::Input(
                    "resident frame structure changed; reopen the session".into(),
                ));
            }
            return Ok(resources.clone());
        }
        let input_param = self.engine.allocate(abi::PF_PARAM_DEF_SIZE, 8)?;
        let params = self
            .engine
            .allocate((parameter_count + 1) * abi::POINTER_SIZE, 8)?;
        let output_world = self.engine.allocate(abi::PF_LAYER_DEF_SIZE, 8)?;
        let input_pixels = self.engine.allocate(input_alloc_bytes, 64)?;
        let guarded_output_bytes = pixel_bytes
            .checked_add(OUTPUT_GUARD_BYTES * 2)
            .ok_or_else(|| ClassicError::Input("guarded output size overflow".into()))?;
        let output_guard_base = self.engine.allocate(guarded_output_bytes, 64)?;
        let output_pixels = output_guard_base + OUTPUT_GUARD_BYTES as u64;
        let mut parameter_definitions = Vec::with_capacity(parameter_count);
        for _ in 0..parameter_count {
            parameter_definitions.push(self.engine.allocate(abi::PF_PARAM_DEF_SIZE, 8)?);
        }
        let mut allocated_layers = Vec::with_capacity(secondary_layers.len());
        let mut seen_slots = BTreeSet::new();
        for layer in secondary_layers {
            if layer.slot == 0
                || layer.slot > parameter_count
                || !seen_slots.insert(layer.slot)
                || layer.width == 0
                || layer.height == 0
            {
                return Err(ClassicError::Input(
                    "secondary layer identity or dimensions are invalid".into(),
                ));
            }
            layer
                .format
                .validate_bytes(layer.width, layer.height, layer.pixels)
                .map_err(|error| ClassicError::Input(error.to_string()))?;
            let (layout, bytes) =
                resident_world_shape(layer.format, layer.width, layer.height, layer.layout)?;
            allocated_layers.push(ResidentLayerResources {
                slot: layer.slot,
                width: layer.width,
                height: layer.height,
                pixels: self.engine.allocate(bytes, 64)?,
                format: layer.format,
                layout,
            });
        }
        let resources = FrameResources {
            width,
            height,
            format,
            input_format,
            pixel_bytes,
            input_alloc_bytes,
            input_param,
            params,
            output_world,
            input_pixels,
            output_guard_base,
            output_pixels,
            parameter_definitions,
            secondary_layers: allocated_layers,
        };
        self.frame_resources = Some(resources.clone());
        Ok(resources)
    }

    pub(super) fn invoke(&mut self, selector: u64) -> Result<u64, GuestError> {
        let report_timings = std::env::var_os("AEXCOMPAT_LOAD_TIMINGS").is_some();
        if report_timings {
            eprintln!("aex_guest_load_timing: event=begin stage=selector selector={selector}");
        }
        let started = std::time::Instant::now();
        let result = self
            .engine
            .call_selector_win64(self.entry, [selector, self.input, self.output, 0, 0, 0]);
        if report_timings {
            eprintln!(
                "aex_guest_load_timing: event=end stage=selector selector={selector} elapsed_ms={} result={}",
                started.elapsed().as_millis(),
                if result.is_ok() { "ok" } else { "error" }
            );
        }
        result
    }

    pub(super) fn write_frame_context(
        &mut self,
        width: u32,
        height: u32,
        current_time: i32,
        time_step: i32,
        total_time: i32,
        time_scale: u32,
    ) -> Result<(), ClassicError> {
        let mut input = vec![0u8; abi::PF_IN_DATA_SIZE];
        self.engine.read(self.input, &mut input)?;
        populate_frame_context(
            &mut input,
            width,
            height,
            current_time,
            time_step,
            total_time,
            time_scale,
        );
        self.engine.write(self.input, &input)?;
        Ok(())
    }

    pub(super) fn end_sequence(&mut self, trace_enabled: bool) -> Result<i32, ClassicError> {
        if !self.sequence_active {
            return Ok(0);
        }
        let result = self.call_with_optional_trace(
            "SEQUENCE_SETDOWN",
            [CMD_SEQUENCE_SETDOWN, self.input, self.output, 0, 0, 0],
            trace_enabled,
        );
        self.sequence_active = false;
        let clear = self.write_input_pointer(abi::IN_SEQUENCE_DATA_OFFSET, 0);
        match result {
            Ok((result, _)) => {
                clear?;
                Ok(result as i32)
            }
            Err(error) => {
                let _ = clear;
                Err(error)
            }
        }
    }

    pub(super) fn end_global(&mut self) -> Result<i32, ClassicError> {
        if !self.global_active {
            return Ok(0);
        }
        // Both disposals go through PF_Cmd_ARBITRARY_CALLBACK and need the
        // plug-in's global data, so they run before GLOBAL_SETDOWN.
        let cleanup = combine_failures(
            self.dispose_arbitrary_values()
                .into_iter()
                .chain(self.dispose_arbitrary_defaults().err())
                .collect(),
        );
        let result = self.invoke(CMD_GLOBAL_SETDOWN);
        self.global_active = false;
        let clear = self.write_input_pointer(abi::IN_GLOBAL_DATA_OFFSET, 0);
        let setdown = match result {
            Ok(result) => clear.map(|()| result as i32).map_err(ClassicError::from),
            Err(error) => Err(selector_guest_error("GLOBAL_SETDOWN", error)),
        };
        settle_global_setdown(setdown, cleanup)
    }

    pub(super) fn read_guest_u64(&mut self, address: u64) -> Result<u64, GuestError> {
        let mut bytes = [0u8; 8];
        self.engine.read(address, &mut bytes)?;
        Ok(u64::from_le_bytes(bytes))
    }

    pub(super) fn read_output_pointer(&mut self, offset: usize) -> Result<u64, GuestError> {
        let mut output = vec![0u8; abi::PF_OUT_DATA_SIZE];
        self.engine.read(self.output, &mut output)?;
        Ok(read_u64(&output, offset))
    }

    pub(super) fn write_input_pointer(
        &mut self,
        offset: usize,
        value: u64,
    ) -> Result<(), GuestError> {
        let mut input = vec![0u8; abi::PF_IN_DATA_SIZE];
        self.engine.read(self.input, &mut input)?;
        write_u64(&mut input, offset, value);
        self.engine.write(self.input, &input)
    }
}
