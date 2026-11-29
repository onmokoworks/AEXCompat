use aex_abi::x86_64_windows as abi;
use serde::Serialize;
use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::backend::{CustomUiRegistration, GuestEngine, UnsupportedSuiteCall};
use crate::gpu_lifecycle::{GpuRenderDiagnostic, RenderBackendRequest};
use crate::pe::PeImage;
use crate::pixel::FramePixelFormat;

use super::abi_constants::{
    CMD_GLOBAL_SETUP, CMD_PARAMS_SETUP, CMD_SEQUENCE_SETUP, MAX_RENDER_HEIGHT, MAX_RENDER_WIDTH,
    PARAM_POPUP, SP_BASIC_ACQUIRE_SUITE_OFFSET, SP_BASIC_RELEASE_SUITE_OFFSET,
    SP_BASIC_SUITE_BYTES, VERSION_SUBVERS_OFFSET, read_i16, read_i32, read_u32, read_u64,
    write_i16, write_i32, write_u32, write_u64,
};
use super::diagnostics::{
    ClassicError, ResidentCloseReport, cleanup_error_code, selector_guest_error,
};
use super::params::{
    ParameterReport, ParameterValue, color_descriptor, component_descriptor, numeric_descriptor,
};
use super::render::RenderReport;
use super::{ClassicHost, build_interact_callbacks, build_utility_callbacks};
#[derive(Clone, Copy, Debug)]
pub struct ResidentLayer<'a> {
    pub slot: usize,
    pub width: u32,
    pub height: u32,
    pub pixels: &'a [u8],
    pub format: FramePixelFormat,
    pub layout: Option<ResidentWorldLayout>,
}

#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResidentWorldLayout {
    pub rowbytes: u32,
    pub padding_byte: u8,
    pub origin_x: i32,
    pub origin_y: i32,
    pub extent: [i32; 4],
}

pub(super) fn resident_world_shape(
    format: FramePixelFormat,
    width: u32,
    height: u32,
    requested: Option<ResidentWorldLayout>,
) -> Result<(ResidentWorldLayout, usize), ClassicError> {
    let packed = format
        .rowbytes(width)
        .map_err(|error| ClassicError::Input(error.to_string()))?;
    let layout = requested.unwrap_or(ResidentWorldLayout {
        rowbytes: packed,
        padding_byte: 0,
        origin_x: 0,
        origin_y: 0,
        extent: [0, 0, width as i32, height as i32],
    });
    if width == 0
        || height == 0
        || width > MAX_RENDER_WIDTH
        || height > MAX_RENDER_HEIGHT
        || layout.rowbytes < packed
        || layout.rowbytes - packed > 256
        || layout.origin_x.unsigned_abs() > 4096
        || layout.origin_y.unsigned_abs() > 4096
        || layout.extent[0] < 0
        || layout.extent[1] < 0
        || layout.extent[2] <= layout.extent[0]
        || layout.extent[3] <= layout.extent[1]
        || layout.extent[2] > width as i32
        || layout.extent[3] > height as i32
    {
        return Err(ClassicError::Input(
            "resident world layout is invalid".into(),
        ));
    }
    let bytes = (layout.rowbytes as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| ClassicError::Input("resident world size overflow".into()))?;
    Ok((layout, bytes))
}

pub(super) fn resident_world_pixels<'a>(
    packed_pixels: &'a [u8],
    format: FramePixelFormat,
    width: u32,
    height: u32,
    layout: ResidentWorldLayout,
) -> Result<Cow<'a, [u8]>, ClassicError> {
    format
        .validate_bytes(width, height, packed_pixels)
        .map_err(|error| ClassicError::Input(error.to_string()))?;
    let packed_rowbytes = format
        .rowbytes(width)
        .map_err(|error| ClassicError::Input(error.to_string()))?
        as usize;
    if layout.rowbytes as usize == packed_rowbytes {
        return Ok(Cow::Borrowed(packed_pixels));
    }
    let mut strided = vec![layout.padding_byte; layout.rowbytes as usize * height as usize];
    for (source, destination) in packed_pixels
        .chunks_exact(packed_rowbytes)
        .zip(strided.chunks_exact_mut(layout.rowbytes as usize))
    {
        destination[..packed_rowbytes].copy_from_slice(source);
    }
    Ok(Cow::Owned(strided))
}

#[derive(Debug)]
pub struct ResidentWorldDump {
    pub slot: usize,
    pub width: u32,
    pub height: u32,
    pub raw_pixels: Vec<u8>,
    pub format: FramePixelFormat,
    pub layout: ResidentWorldLayout,
}

#[derive(Clone, Debug, Serialize)]
pub struct SetupReport {
    pub schema_version: u32,
    pub execution_backend: &'static str,
    pub global_setup_error: i32,
    pub params_setup_error: i32,
    pub advertised_num_params: i32,
    pub out_flags: u32,
    pub out_flags2: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_ui: Option<CustomUiRegistration>,
    pub parameters: Vec<ParameterReport>,
    pub suite_requests: Vec<String>,
    pub unsupported_suite_calls: Vec<UnsupportedSuiteCall>,
    pub dropped_unsupported_suite_calls: u64,
}

#[derive(Clone)]
pub(super) struct ResidentLayerResources {
    pub(super) slot: usize,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pixels: u64,
    pub(super) format: FramePixelFormat,
    pub(super) layout: ResidentWorldLayout,
}

impl ClassicHost {
    #[cfg(test)]
    pub(crate) fn from_test_engine(
        mut engine: GuestEngine<'static>,
        entry: u64,
    ) -> Result<Self, ClassicError> {
        let input = engine.allocate(abi::PF_IN_DATA_SIZE, 8)?;
        let output = engine.allocate(abi::PF_OUT_DATA_SIZE, 8)?;
        let mut input_bytes = vec![0u8; abi::PF_IN_DATA_SIZE];
        input_bytes[..abi::PF_INTERACT_CALLBACKS_SIZE]
            .copy_from_slice(&build_interact_callbacks(&engine));
        write_u64(&mut input_bytes, abi::IN_EFFECT_REF_OFFSET, 1);
        write_i32(&mut input_bytes, abi::IN_QUALITY_OFFSET, 1);
        write_i16(&mut input_bytes, abi::IN_VERSION_OFFSET, 13);
        write_i16(
            &mut input_bytes,
            abi::IN_VERSION_OFFSET + VERSION_SUBVERS_OFFSET,
            29,
        );
        write_u32(&mut input_bytes, abi::IN_APPL_ID_OFFSET, 0x4658_5443);
        write_i32(&mut input_bytes, abi::IN_NUM_PARAMS_OFFSET, 1);
        crate::geometry::input(&mut input_bytes);
        engine.write(input, &input_bytes)?;
        engine.write(output, &vec![0u8; abi::PF_OUT_DATA_SIZE])?;
        Ok(Self {
            engine,
            entry,
            input,
            output,
            trace_output_pixel: None,
            setup_report: None,
            global_active: false,
            sequence_active: false,
            frame_resources: None,
            ui_drags: BTreeMap::new(),
            ui_event_extra: None,
            ui_contexts: BTreeMap::new(),
            user_changed_extra: None,
            arbitrary_extra: None,
            arbitrary_values: Vec::new(),
            resident_frames: 0,
            resident_frame_setdown_error: 0,
            expected_output_header: None,
            negotiated_buffer: None,
            last_gpu_diagnostic: GpuRenderDiagnostic::pending(RenderBackendRequest::Cpu),
        })
    }

    pub fn new(image: &PeImage) -> Result<Self, ClassicError> {
        Self::new_with_effect(image, None)
    }

    pub fn new_with_effect(
        image: &PeImage,
        effect_selector: Option<&str>,
    ) -> Result<Self, ClassicError> {
        Self::from_engine_with_effect(GuestEngine::load(image)?, image, effect_selector)
    }

    /// Finish Classic-host construction from an already loaded engine. This is
    /// used by forkserver children after they attach the same-SHA primary from
    /// a deferred template; ordinary callers should use `new_with_effect`.
    pub fn from_engine_with_effect(
        mut engine: GuestEngine<'static>,
        image: &PeImage,
        effect_selector: Option<&str>,
    ) -> Result<Self, ClassicError> {
        engine.validate_attached_primary(image)?;
        let input = engine.allocate(abi::PF_IN_DATA_SIZE, 8)?;
        let output = engine.allocate(abi::PF_OUT_DATA_SIZE, 8)?;
        let utils = engine.allocate(abi::PF_UTIL_CALLBACKS_SIZE, 8)?;
        let pica_basic = engine.allocate(SP_BASIC_SUITE_BYTES, 8)?;

        let mut input_bytes = vec![0u8; abi::PF_IN_DATA_SIZE];
        input_bytes[..abi::PF_INTERACT_CALLBACKS_SIZE]
            .copy_from_slice(&build_interact_callbacks(&engine));
        write_u64(&mut input_bytes, abi::IN_UTILS_OFFSET, utils);
        write_u64(&mut input_bytes, abi::IN_PICA_BASICP_OFFSET, pica_basic);
        write_u64(&mut input_bytes, abi::IN_EFFECT_REF_OFFSET, 1);
        write_i32(&mut input_bytes, abi::IN_QUALITY_OFFSET, 1);
        write_i16(&mut input_bytes, abi::IN_VERSION_OFFSET, 13);
        write_i16(
            &mut input_bytes,
            abi::IN_VERSION_OFFSET + VERSION_SUBVERS_OFFSET,
            29,
        );
        write_u32(&mut input_bytes, abi::IN_APPL_ID_OFFSET, 0x4658_5443);
        write_i32(&mut input_bytes, abi::IN_NUM_PARAMS_OFFSET, 1);
        write_i32(&mut input_bytes, abi::IN_TIME_STEP_OFFSET, 1);
        write_i32(&mut input_bytes, abi::IN_LOCAL_TIME_STEP_OFFSET, 1);
        write_u32(&mut input_bytes, abi::IN_TIME_SCALE_OFFSET, 1);
        for offset in [
            abi::IN_DOWNSAMPLE_X_OFFSET,
            abi::IN_DOWNSAMPLE_Y_OFFSET,
            abi::IN_PIXEL_ASPECT_RATIO_OFFSET,
        ] {
            write_i32(&mut input_bytes, offset, 1);
            write_i32(&mut input_bytes, offset + 4, 1);
        }
        crate::geometry::input(&mut input_bytes);
        engine.write(input, &input_bytes)?;
        engine.write(output, &vec![0u8; abi::PF_OUT_DATA_SIZE])?;
        let mut pica_bytes = [0u8; SP_BASIC_SUITE_BYTES];
        write_u64(
            &mut pica_bytes,
            SP_BASIC_ACQUIRE_SUITE_OFFSET,
            engine.acquire_suite_callback_address(),
        );
        write_u64(
            &mut pica_bytes,
            SP_BASIC_RELEASE_SUITE_OFFSET,
            engine.noop_callback_address(),
        );
        engine.write(pica_basic, &pica_bytes)?;
        let utility_bytes = build_utility_callbacks(&engine);
        engine.write(utils, &utility_bytes)?;
        let entry = engine.resolve_effect_entry(image, effect_selector, pica_basic)?;
        Ok(Self {
            engine,
            entry,
            input,
            output,
            trace_output_pixel: None,
            setup_report: None,
            global_active: false,
            sequence_active: false,
            frame_resources: None,
            ui_drags: BTreeMap::new(),
            ui_event_extra: None,
            ui_contexts: BTreeMap::new(),
            user_changed_extra: None,
            arbitrary_extra: None,
            arbitrary_values: Vec::new(),
            resident_frames: 0,
            resident_frame_setdown_error: 0,
            expected_output_header: None,
            negotiated_buffer: None,
            last_gpu_diagnostic: GpuRenderDiagnostic::pending(RenderBackendRequest::Cpu),
        })
    }

    pub fn setup(&mut self) -> Result<SetupReport, ClassicError> {
        if let Some(report) = &self.setup_report {
            return Ok(report.clone());
        }
        let global_setup_error =
            self.invoke(CMD_GLOBAL_SETUP)
                .map_err(|source| selector_guest_error("GLOBAL_SETUP", source))? as i32;
        if global_setup_error != 0 {
            return Err(ClassicError::Selector {
                selector: "GLOBAL_SETUP",
                error: global_setup_error,
            });
        }
        self.global_active = true;
        let mut output = vec![0u8; abi::PF_OUT_DATA_SIZE];
        self.engine.read(self.output, &mut output)?;
        let global_data = read_u64(&output, abi::OUT_GLOBAL_DATA_OFFSET);
        let mut input = vec![0u8; abi::PF_IN_DATA_SIZE];
        self.engine.read(self.input, &mut input)?;
        write_u64(&mut input, abi::IN_GLOBAL_DATA_OFFSET, global_data);
        self.engine.write(self.input, &input)?;
        let params_setup_error =
            self.invoke(CMD_PARAMS_SETUP)
                .map_err(|source| selector_guest_error("PARAMS_SETUP", source))? as i32;
        if params_setup_error != 0 {
            return Err(ClassicError::Selector {
                selector: "PARAMS_SETUP",
                error: params_setup_error,
            });
        }
        self.engine.read(self.output, &mut output)?;
        let advertised_num_params = read_i32(&output, abi::OUT_NUM_PARAMS_OFFSET);
        let out_flags = read_u32(&output, abi::OUT_OUT_FLAGS_OFFSET);
        let out_flags2 = read_u32(&output, abi::OUT_OUT_FLAGS2_OFFSET);
        self.engine.read(self.input, &mut input)?;
        write_i32(&mut input, abi::IN_NUM_PARAMS_OFFSET, advertised_num_params);
        self.engine.write(self.input, &input)?;
        let parameters = self
            .engine
            .parameters()
            .iter()
            .enumerate()
            .map(|(offset, param)| {
                let (default_value, valid_min, valid_max, slider_min, slider_max, precision) =
                    numeric_descriptor(&param.bytes, param.param_type);
                let (current_color, default_color) =
                    color_descriptor(&param.bytes, param.param_type);
                let (current_components, default_components) =
                    component_descriptor(&param.bytes, param.param_type);
                let choices =
                    if param.param_type == PARAM_POPUP {
                        let pointer =
                            read_u64(&param.bytes, abi::PARAM_U_OFFSET + abi::POPUP_NAMES_OFFSET);
                        Some(self.read_guest_text(pointer, 4096).map_err(|error| {
                        ClassicError::Input(format!(
                            "popup choices for slot {} index {} name {:?} at {pointer:#x}: {error}",
                            offset + 1, param.index, param.name
                        ))
                    })?)
                    } else {
                        None
                    };
                Ok(ParameterReport {
                    slot: offset + 1,
                    index: param.index,
                    param_type: param.param_type,
                    name: param.name.clone(),
                    ui_flags: read_u32(&param.bytes, abi::PARAM_UI_FLAGS_OFFSET),
                    flags: read_u32(&param.bytes, abi::PARAM_FLAGS_OFFSET),
                    ui_width: read_i16(&param.bytes, abi::PARAM_UI_WIDTH_OFFSET).max(0) as u16,
                    ui_height: read_i16(&param.bytes, abi::PARAM_UI_HEIGHT_OFFSET).max(0) as u16,
                    choices,
                    default_value,
                    valid_min,
                    valid_max,
                    slider_min,
                    slider_max,
                    precision,
                    current_color,
                    default_color,
                    current_components,
                    default_components,
                })
            })
            .collect::<Result<Vec<_>, ClassicError>>()?;
        let report = SetupReport {
            schema_version: 1,
            execution_backend: self.engine.backend_name(),
            global_setup_error,
            params_setup_error,
            advertised_num_params,
            out_flags,
            out_flags2,
            custom_ui: self.engine.custom_ui_registration(),
            parameters,
            suite_requests: self.engine.suite_requests().to_vec(),
            unsupported_suite_calls: self.engine.unsupported_suite_calls().to_vec(),
            dropped_unsupported_suite_calls: self.engine.dropped_unsupported_suite_calls(),
        };
        self.setup_report = Some(report.clone());
        Ok(report)
    }

    fn read_guest_text(&self, address: u64, limit: usize) -> Result<String, ClassicError> {
        if address == 0 {
            return Ok(String::new());
        }
        let mut bytes = Vec::new();
        for offset in 0..limit {
            let mut byte = [0u8; 1];
            self.engine.read(address + offset as u64, &mut byte)?;
            if byte[0] == 0 {
                return Ok(String::from_utf8_lossy(&bytes).into_owned());
            }
            bytes.push(byte[0]);
        }
        Err(ClassicError::Input(
            "popup choice text exceeds the 4096-byte setup bound".into(),
        ))
    }

    pub fn begin_resident_session(
        &mut self,
        width: u32,
        height: u32,
        time_scale: u32,
    ) -> Result<SetupReport, ClassicError> {
        if width == 0
            || height == 0
            || width > MAX_RENDER_WIDTH
            || height > MAX_RENDER_HEIGHT
            || time_scale == 0
        {
            return Err(ClassicError::Input(format!(
                "resident session requires dimensions within 1x1..={MAX_RENDER_WIDTH}x{MAX_RENDER_HEIGHT} and nonzero time scale"
            )));
        }
        let setup = match self.setup() {
            Ok(setup) => setup,
            Err(error) => {
                let _ = self.end_global();
                return Err(error);
            }
        };
        if let Err(error) = self.write_frame_context(width, height, 0, 1, 0, time_scale) {
            let _ = self.end_global();
            return Err(error);
        }
        if !self.sequence_active {
            let result = match self.invoke(CMD_SEQUENCE_SETUP) {
                Ok(result) => result as i32,
                Err(error) => {
                    let _ = self.end_global();
                    return Err(selector_guest_error("SEQUENCE_SETUP", error));
                }
            };
            if result != 0 {
                let _ = self.end_global();
                return Err(ClassicError::Selector {
                    selector: "SEQUENCE_SETUP",
                    error: result,
                });
            }
            self.sequence_active = true;
            let sequence_data = match self.read_output_pointer(abi::OUT_SEQUENCE_DATA_OFFSET) {
                Ok(sequence_data) => sequence_data,
                Err(error) => {
                    let _ = self.end_sequence(false);
                    let _ = self.end_global();
                    return Err(error.into());
                }
            };
            if let Err(error) =
                self.write_input_pointer(abi::IN_SEQUENCE_DATA_OFFSET, sequence_data)
            {
                let _ = self.end_sequence(false);
                let _ = self.end_global();
                return Err(error.into());
            }
        }
        Ok(setup)
    }

    pub fn render_resident_argb8(
        &mut self,
        width: u32,
        height: u32,
        current_time: i32,
        time_scale: u32,
        input_argb8: &[u8],
        parameter_values: &[ParameterValue],
    ) -> Result<RenderReport, ClassicError> {
        self.render_resident_pixels(
            width,
            height,
            current_time,
            time_scale,
            FramePixelFormat::Argb8,
            input_argb8,
            parameter_values,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_resident_pixels(
        &mut self,
        width: u32,
        height: u32,
        current_time: i32,
        time_scale: u32,
        format: FramePixelFormat,
        input_pixels: &[u8],
        parameter_values: &[ParameterValue],
    ) -> Result<RenderReport, ClassicError> {
        self.render_resident_pixels_mode(
            width,
            height,
            current_time,
            1,
            0,
            time_scale,
            format,
            None,
            input_pixels,
            parameter_values,
            true,
            &[],
            None,
            false,
            None,
        )
    }

    /// Render a protocol frame without collecting diagnostic input worlds or a preview.
    /// The resident response uses only the raw output, its digest, and guard state.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_resident_frame_pixels(
        &mut self,
        width: u32,
        height: u32,
        current_time: i32,
        time_scale: u32,
        format: FramePixelFormat,
        input_pixels: &[u8],
        parameter_values: &[ParameterValue],
    ) -> Result<RenderReport, ClassicError> {
        self.render_resident_pixels_mode(
            width,
            height,
            current_time,
            1,
            0,
            time_scale,
            format,
            None,
            input_pixels,
            parameter_values,
            true,
            &[],
            None,
            true,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_resident_fixture_pixels(
        &mut self,
        width: u32,
        height: u32,
        current_time: i32,
        time_step: i32,
        total_time: i32,
        time_scale: u32,
        format: FramePixelFormat,
        input_format: FramePixelFormat,
        input_pixels: &[u8],
        parameter_values: &[ParameterValue],
        secondary_layers: &[ResidentLayer<'_>],
        smart: bool,
        primary_layout: Option<ResidentWorldLayout>,
    ) -> Result<RenderReport, ClassicError> {
        self.render_resident_pixels_mode(
            width,
            height,
            current_time,
            time_step,
            total_time,
            time_scale,
            format,
            Some(input_format),
            input_pixels,
            parameter_values,
            true,
            secondary_layers,
            Some(smart),
            false,
            primary_layout,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn probe_resident_fixture_pixels(
        &mut self,
        width: u32,
        height: u32,
        time_scale: u32,
        format: FramePixelFormat,
        input_format: FramePixelFormat,
        input_pixels: &[u8],
        secondary_layers: &[ResidentLayer<'_>],
        smart: bool,
        primary_layout: Option<ResidentWorldLayout>,
    ) -> Result<RenderReport, ClassicError> {
        self.render_resident_pixels_mode(
            width,
            height,
            0,
            1,
            0,
            time_scale,
            format,
            Some(input_format),
            input_pixels,
            &[],
            false,
            secondary_layers,
            Some(smart),
            false,
            primary_layout,
        )
    }

    pub fn probe_resident_argb8(
        &mut self,
        width: u32,
        height: u32,
        time_scale: u32,
        input_argb8: &[u8],
    ) -> Result<RenderReport, ClassicError> {
        self.probe_resident_pixels(
            width,
            height,
            time_scale,
            FramePixelFormat::Argb8,
            input_argb8,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn probe_resident_pixels(
        &mut self,
        width: u32,
        height: u32,
        time_scale: u32,
        format: FramePixelFormat,
        input_pixels: &[u8],
    ) -> Result<RenderReport, ClassicError> {
        self.render_resident_pixels_mode(
            width,
            height,
            0,
            1,
            0,
            time_scale,
            format,
            None,
            input_pixels,
            &[],
            false,
            &[],
            None,
            false,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_resident_pixels_mode(
        &mut self,
        width: u32,
        height: u32,
        current_time: i32,
        time_step: i32,
        total_time: i32,
        time_scale: u32,
        format: FramePixelFormat,
        input_format: Option<FramePixelFormat>,
        input_pixels: &[u8],
        parameter_values: &[ParameterValue],
        count_frame: bool,
        secondary_layers: &[ResidentLayer<'_>],
        smart_override: Option<bool>,
        compact_report: bool,
        primary_layout: Option<ResidentWorldLayout>,
    ) -> Result<RenderReport, ClassicError> {
        if !self.sequence_active {
            return Err(ClassicError::Input(
                "resident session has not been opened".into(),
            ));
        }
        self.write_frame_context(
            width,
            height,
            current_time,
            time_step,
            total_time,
            time_scale,
        )?;
        let report = self
            .render_pixels_with_request_mode(
                width,
                height,
                format,
                input_format,
                input_pixels,
                parameter_values,
                [0, 0, width as i32, height as i32],
                false,
                false,
                true,
                RenderBackendRequest::Cpu,
                secondary_layers,
                smart_override,
                compact_report,
                primary_layout,
            )?
            .0;
        if count_frame {
            self.resident_frames += 1;
        }
        Ok(report)
    }

    pub fn close_resident_session(&mut self) -> ResidentCloseReport {
        let sequence_setdown_error = cleanup_error_code(self.end_sequence(false));
        let global_setdown_result = self.end_global();
        let global_setdown_diagnostic = global_setdown_result
            .as_ref()
            .err()
            .map(|error| self.resident_failure_diagnostic("global_setdown", error));
        let global_setdown_error = cleanup_error_code(global_setdown_result);
        ResidentCloseReport {
            schema_version: 1,
            execution_backend: self.engine.backend_name(),
            frames_rendered: self.resident_frames,
            frame_setdown_error: self.resident_frame_setdown_error,
            sequence_setdown_error,
            global_setdown_error,
            global_setdown_diagnostic,
            suite_requests: self.engine.suite_requests().to_vec(),
            unsupported_suite_calls: self.engine.unsupported_suite_calls().to_vec(),
            dropped_unsupported_suite_calls: self.engine.dropped_unsupported_suite_calls(),
            session_clean: self.resident_frame_setdown_error == 0
                && sequence_setdown_error == 0
                && global_setdown_error == 0,
        }
    }
}
