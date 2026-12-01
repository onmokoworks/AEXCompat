use aex_abi::x86_64_windows as abi;
use serde::Serialize;
use std::collections::BTreeSet;

#[cfg(test)]
use crate::pixel::FramePixelFormat;

use super::ClassicHost;
use super::abi_constants::{
    ANGLE_DEFAULT_OFFSET, ARBITRARY_VALUE_HANDLE_OFFSET, CMD_USER_CHANGED_PARAM,
    FIXED_SLIDER_PRECISION_OFFSET, LAYER_DEFAULT_OFFSET, PARAM_ANGLE, PARAM_ARBITRARY_DATA,
    PARAM_CHECKBOX, PARAM_COLOR, PARAM_FIXED_SLIDER, PARAM_FLOAT_SLIDER, PARAM_LAYER, PARAM_POINT,
    PARAM_POINT3D, PARAM_POPUP, PARAM_SLIDER, POINT_DEFAULT_X_OFFSET, POINT_DEFAULT_Y_OFFSET,
    POINT_VALUE_X_OFFSET, POINT_VALUE_Y_OFFSET, POINT3D_DEFAULT_OFFSET, read_f32, read_f64,
    read_i16, read_i32, read_u32, write_i32,
};
use super::diagnostics::{ClassicError, selector_guest_error};
#[cfg(test)]
use super::render::FrameResources;
#[derive(Clone, Debug, Serialize)]
pub struct ParameterReport {
    pub slot: usize,
    pub index: i32,
    pub param_type: i32,
    pub name: String,
    pub ui_flags: u32,
    pub flags: u32,
    pub ui_width: u16,
    pub ui_height: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choices: Option<String>,
    pub default_value: Option<f64>,
    pub valid_min: Option<f64>,
    pub valid_max: Option<f64>,
    pub slider_min: Option<f64>,
    pub slider_max: Option<f64>,
    pub precision: Option<i16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_color: Option<[u8; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_color: Option<[u8; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_components: Option<Vec<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_components: Option<Vec<f64>>,
}

#[derive(Clone, Debug)]
pub struct ParameterValue {
    pub slot: Option<usize>,
    pub name: String,
    pub value: Option<f64>,
    pub color: Option<[u8; 4]>,
    pub point: Option<[f64; 2]>,
    pub angle: Option<f64>,
    pub point3d: Option<[f64; 3]>,
}

#[derive(Debug, Serialize)]
pub struct AppliedParameter {
    pub slot: usize,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub point: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub point3d: Option<[f64; 3]>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ParameterUiState {
    pub slot: usize,
    pub ui_flags: u32,
    pub flags: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct UserChangedReport {
    pub slot: usize,
    pub selector_error: i32,
    pub parameters: Vec<ParameterUiState>,
}

impl ClassicHost {
    pub fn apply_resident_parameter_values(
        &mut self,
        parameter_values: &[ParameterValue],
    ) -> Result<(), ClassicError> {
        let resources = self.frame_resources.as_ref().ok_or_else(|| {
            ClassicError::Input("resident parameters have not been prepared".into())
        })?;
        let mut seen_slots = BTreeSet::new();
        let mut pending_writes = Vec::with_capacity(parameter_values.len());
        for requested in parameter_values {
            let slot = requested.slot.ok_or_else(|| {
                ClassicError::Input("resident parameter update requires an exact slot".into())
            })?;
            if slot == 0 || slot > resources.parameter_definitions.len() || !seen_slots.insert(slot)
            {
                return Err(ClassicError::Input(format!(
                    "resident parameter slot {slot} is invalid or duplicated"
                )));
            }
            let mut definition = vec![0u8; abi::PF_PARAM_DEF_SIZE];
            self.engine
                .read(resources.parameter_definitions[slot - 1], &mut definition)?;
            let param_type = read_i32(&definition, abi::PARAM_PARAM_TYPE_OFFSET);
            apply_parameter_value_for_layer(
                &mut definition,
                param_type,
                requested,
                resources.width,
                resources.height,
            )?;
            pending_writes.push((resources.parameter_definitions[slot - 1], definition));
        }
        for (address, definition) in pending_writes {
            self.engine.write(address, &definition)?;
        }
        Ok(())
    }

    pub fn user_changed_parameter(
        &mut self,
        slot: usize,
    ) -> Result<UserChangedReport, ClassicError> {
        if !self.sequence_active {
            return Err(ClassicError::Input(
                "resident session has not been opened".into(),
            ));
        }
        let resources = self.frame_resources.as_ref().ok_or_else(|| {
            ClassicError::Input("resident parameters have not been prepared".into())
        })?;
        if slot == 0 || slot > resources.parameter_definitions.len() {
            return Err(ClassicError::Input(format!(
                "user-changed parameter slot {slot} is invalid"
            )));
        }
        let params = resources.params;
        let definitions = resources.parameter_definitions.clone();
        let extra = match self.user_changed_extra {
            Some(extra) => extra,
            None => {
                let extra = self
                    .engine
                    .allocate(abi::PF_USER_CHANGED_PARAM_EXTRA_SIZE, 4)?;
                self.user_changed_extra = Some(extra);
                extra
            }
        };
        let mut extra_bytes = vec![0u8; abi::PF_USER_CHANGED_PARAM_EXTRA_SIZE];
        write_i32(
            &mut extra_bytes,
            abi::USER_CHANGED_PARAM_INDEX_OFFSET,
            slot as i32,
        );
        self.engine.write(extra, &extra_bytes)?;
        #[cfg(any(not(feature = "native-carrier"), not(target_os = "macos")))]
        let previous_ui_session = self.engine.enter_temporary_ui_session()?;
        let selector_result = self.engine.call_selector_win64(
            self.entry,
            [
                CMD_USER_CHANGED_PARAM,
                self.input,
                self.output,
                params,
                0,
                extra,
            ],
        );
        #[cfg(any(not(feature = "native-carrier"), not(target_os = "macos")))]
        self.engine.restore_ui_session(previous_ui_session);
        let selector_error = selector_result
            .map_err(|source| selector_guest_error("USER_CHANGED_PARAM", source))?
            as i32;
        if selector_error != 0 {
            return Err(ClassicError::Selector {
                selector: "USER_CHANGED_PARAM",
                error: selector_error,
            });
        }
        let mut parameters = Vec::with_capacity(definitions.len());
        for (index, definition) in definitions.into_iter().enumerate() {
            let mut bytes = vec![0u8; abi::PF_PARAM_DEF_SIZE];
            self.engine.read(definition, &mut bytes)?;
            parameters.push(ParameterUiState {
                slot: index + 1,
                ui_flags: read_u32(&bytes, abi::PARAM_UI_FLAGS_OFFSET),
                flags: read_u32(&bytes, abi::PARAM_FLAGS_OFFSET),
            });
        }
        Ok(UserChangedReport {
            slot,
            selector_error,
            parameters,
        })
    }

    #[cfg(test)]
    pub(crate) fn prepare_test_user_changed_parameters(
        &mut self,
        definitions: Vec<Vec<u8>>,
    ) -> Result<(), ClassicError> {
        let params = self
            .engine
            .allocate((definitions.len() + 1) * abi::POINTER_SIZE, 8)?;
        let mut parameter_definitions = Vec::with_capacity(definitions.len());
        for (index, definition) in definitions.into_iter().enumerate() {
            if definition.len() != abi::PF_PARAM_DEF_SIZE {
                return Err(ClassicError::Input(
                    "test parameter definition has the wrong size".into(),
                ));
            }
            let address = self.engine.allocate(abi::PF_PARAM_DEF_SIZE, 8)?;
            self.engine.write(address, &definition)?;
            self.engine
                .write_u64(params + ((index + 1) * abi::POINTER_SIZE) as u64, address)?;
            parameter_definitions.push(address);
        }
        let placeholder = self.engine.allocate(1, 1)?;
        #[cfg(any(not(feature = "native-carrier"), not(target_os = "macos")))]
        self.engine
            .set_test_parameter_definitions(parameter_definitions.clone());
        self.sequence_active = true;
        self.frame_resources = Some(FrameResources {
            width: 1,
            height: 1,
            format: FramePixelFormat::Argb8,
            input_format: FramePixelFormat::Argb8,
            pixel_bytes: 4,
            input_alloc_bytes: 4,
            input_param: placeholder,
            params,
            output_world: placeholder,
            input_pixels: placeholder,
            output_guard_base: placeholder,
            output_pixels: placeholder,
            parameter_definitions,
            secondary_layers: Vec::new(),
        });
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn test_user_changed_extra(&self) -> Option<u64> {
        self.user_changed_extra
    }

    #[cfg(all(test, any(not(feature = "native-carrier"), not(target_os = "macos"))))]
    pub(crate) fn test_ui_session_enabled(&self) -> bool {
        self.engine.ui_session_enabled()
    }

    #[cfg(test)]
    pub(crate) fn test_engine_mut(&mut self) -> &mut crate::backend::GuestEngine<'static> {
        &mut self.engine
    }

    #[cfg(test)]
    pub(crate) fn test_input_address(&self) -> u64 {
        self.input
    }
}

pub(super) fn materialize_default(
    definition: &mut [u8],
    param_type: i32,
    width: u32,
    height: u32,
) -> Result<(), String> {
    let union = abi::PARAM_U_OFFSET;
    match param_type {
        PARAM_SLIDER | PARAM_FIXED_SLIDER => {
            definition.copy_within(
                union + abi::SLIDER_DEFAULT_OFFSET
                    ..union + abi::SLIDER_DEFAULT_OFFSET + abi::SLIDER_DEFAULT_SIZE,
                union,
            );
        }
        PARAM_ANGLE => {
            definition.copy_within(
                union + ANGLE_DEFAULT_OFFSET..union + ANGLE_DEFAULT_OFFSET + 4,
                union,
            );
        }
        PARAM_CHECKBOX => {
            let value = definition[union + abi::CHECKBOX_DEFAULT_OFFSET] as u32;
            definition[union..union + 4].copy_from_slice(&value.to_le_bytes());
        }
        PARAM_COLOR => {
            definition.copy_within(
                union + abi::PF_PIXEL_SIZE..union + abi::PF_PIXEL_SIZE * 2,
                union,
            );
        }
        PARAM_ARBITRARY_DATA => {
            // PF_ADD_ARBITRARY2 initializes the value to null independently of
            // the optional default handle. The render-time value is a private
            // COPY of the default that ClassicHost obtains through
            // PF_Cmd_ARBITRARY_CALLBACK; it is never the default handle itself,
            // and a null default simply leaves the value uninitialized.
            definition[union + ARBITRARY_VALUE_HANDLE_OFFSET
                ..union + ARBITRARY_VALUE_HANDLE_OFFSET + abi::ARBITRARY_VALUE_SIZE]
                .copy_from_slice(&0u64.to_le_bytes());
        }
        PARAM_POPUP => {
            let value = i16::from_le_bytes(
                definition[union + abi::POPUP_DEFAULT_OFFSET
                    ..union + abi::POPUP_DEFAULT_OFFSET + abi::POPUP_DEFAULT_SIZE]
                    .try_into()
                    .expect("generated popup default is two bytes"),
            ) as i32;
            definition[union..union + 4].copy_from_slice(&value.to_le_bytes());
        }
        PARAM_FLOAT_SLIDER => {
            let value = f32::from_le_bytes(
                definition[union + abi::FLOAT_SLIDER_DEFAULT_OFFSET
                    ..union + abi::FLOAT_SLIDER_DEFAULT_OFFSET + abi::FLOAT_SLIDER_DEFAULT_SIZE]
                    .try_into()
                    .expect("generated float slider default is four bytes"),
            ) as f64;
            definition[union..union + 8].copy_from_slice(&value.to_le_bytes());
        }
        PARAM_POINT => {
            let coordinate = |default_offset, extent: u32| {
                let percent = read_i32(definition, union + default_offset) as f64 / 65536.0;
                (percent * f64::from(extent) * 65536.0 / 100.0).round() as i32
            };
            let x = coordinate(POINT_DEFAULT_X_OFFSET, width);
            let y = coordinate(POINT_DEFAULT_Y_OFFSET, height);
            definition[union..union + 4].copy_from_slice(&x.to_le_bytes());
            definition[union + 4..union + 8].copy_from_slice(&y.to_le_bytes());
        }
        PARAM_POINT3D => {
            for (component, extent) in [width, height, height].into_iter().enumerate() {
                let offset = union + POINT3D_DEFAULT_OFFSET + component * 8;
                let percent = f64::from_le_bytes(
                    definition[offset..offset + 8]
                        .try_into()
                        .expect("point3d default is eight bytes"),
                );
                let pixels = if width > 0 && height > 0 {
                    percent / 100.0 * f64::from(extent)
                } else {
                    percent
                };
                definition[union + component * 8..union + component * 8 + 8]
                    .copy_from_slice(&pixels.to_le_bytes());
            }
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn materialize_layer_world(definition: &mut [u8], param_type: i32, input_world: &[u8]) {
    if param_type == PARAM_LAYER
        && definition.len() >= abi::PARAM_U_OFFSET + abi::PF_LAYER_DEF_SIZE
        && read_i32(definition, abi::PARAM_U_OFFSET + LAYER_DEFAULT_OFFSET) == -1
        && input_world.len() == abi::PF_LAYER_DEF_SIZE
    {
        definition[abi::PARAM_U_OFFSET..abi::PARAM_U_OFFSET + abi::PF_LAYER_DEF_SIZE]
            .copy_from_slice(input_world);
    }
}

#[cfg(test)]
pub(super) fn apply_parameter_value(
    definition: &mut [u8],
    param_type: i32,
    requested: &ParameterValue,
) -> Result<(), ClassicError> {
    apply_parameter_value_for_layer(definition, param_type, requested, 0, 0)
}

pub(super) fn apply_parameter_value_for_layer(
    definition: &mut [u8],
    param_type: i32,
    requested: &ParameterValue,
    width: u32,
    height: u32,
) -> Result<(), ClassicError> {
    if param_type == PARAM_COLOR {
        let color = requested.color.ok_or_else(|| {
            ClassicError::Input("color parameter requires four ARGB8 components".into())
        })?;
        if requested.value.is_some()
            || requested.point.is_some()
            || requested.angle.is_some()
            || requested.point3d.is_some()
        {
            return Err(ClassicError::Input(
                "color parameter accepts only ARGB8 components".into(),
            ));
        }
        definition[abi::PARAM_U_OFFSET..abi::PARAM_U_OFFSET + abi::PF_PIXEL_SIZE]
            .copy_from_slice(&color);
        return Ok(());
    }
    if param_type == PARAM_POINT {
        let [x, y] = requested.point.ok_or_else(|| {
            ClassicError::Input("point parameter requires two comma-separated values".into())
        })?;
        if requested.value.is_some()
            || requested.color.is_some()
            || !x.is_finite()
            || !y.is_finite()
        {
            return Err(ClassicError::Input(
                "point parameter components must be finite and typed".into(),
            ));
        }
        for (offset, value, extent) in [
            (POINT_VALUE_X_OFFSET, x, width),
            (POINT_VALUE_Y_OFFSET, y, height),
        ] {
            let pixels = if width > 0 && height > 0 {
                value / 100.0 * f64::from(extent)
            } else {
                value
            };
            let fixed = pixels.clamp(-32768.0, 32767.0) * 65536.0;
            definition[abi::PARAM_U_OFFSET + offset..abi::PARAM_U_OFFSET + offset + 4]
                .copy_from_slice(&(fixed.round() as i32).to_le_bytes());
        }
        return Ok(());
    }
    if param_type == PARAM_ANGLE {
        let angle = requested.angle.ok_or_else(|| {
            ClassicError::Input("angle parameter requires one typed component".into())
        })?;
        if requested.value.is_some()
            || requested.color.is_some()
            || requested.point.is_some()
            || requested.point3d.is_some()
            || !angle.is_finite()
        {
            return Err(ClassicError::Input(
                "angle parameter component must be finite and typed".into(),
            ));
        }
        let fixed = angle * 65536.0;
        if fixed < i32::MIN as f64 || fixed > i32::MAX as f64 {
            return Err(ClassicError::Input(format!(
                "angle component is outside 16.16 range: {angle}"
            )));
        }
        definition[abi::PARAM_U_OFFSET..abi::PARAM_U_OFFSET + 4]
            .copy_from_slice(&(fixed.round() as i32).to_le_bytes());
        return Ok(());
    }
    if param_type == PARAM_POINT3D {
        let values = requested.point3d.ok_or_else(|| {
            ClassicError::Input("point3d parameter requires three typed components".into())
        })?;
        if requested.value.is_some()
            || requested.color.is_some()
            || requested.point.is_some()
            || requested.angle.is_some()
            || values.iter().any(|value| !value.is_finite())
        {
            return Err(ClassicError::Input(
                "point3d parameter components must be finite and typed".into(),
            ));
        }
        for (index, (value, extent)) in values.into_iter().zip([width, height, height]).enumerate()
        {
            let pixels = if width > 0 && height > 0 {
                value / 100.0 * f64::from(extent)
            } else {
                value
            };
            definition[abi::PARAM_U_OFFSET + index * 8..abi::PARAM_U_OFFSET + index * 8 + 8]
                .copy_from_slice(&pixels.to_le_bytes());
        }
        return Ok(());
    }
    if requested.color.is_some() {
        return Err(ClassicError::Input(format!(
            "parameter type {param_type} does not accept an ARGB8 color value"
        )));
    }
    if requested.point.is_some() {
        return Err(ClassicError::Input(format!(
            "parameter type {param_type} does not accept a point value"
        )));
    }
    if requested.angle.is_some() || requested.point3d.is_some() {
        return Err(ClassicError::Input(format!(
            "parameter type {param_type} does not accept component values"
        )));
    }
    let value = requested.value.ok_or_else(|| {
        ClassicError::Input(format!(
            "parameter type {param_type} requires a numeric value"
        ))
    })?;
    if !value.is_finite() {
        return Err(ClassicError::Input(
            "parameter values must be finite".into(),
        ));
    }
    let union = abi::PARAM_U_OFFSET;
    match param_type {
        PARAM_SLIDER | PARAM_POPUP => {
            definition[union..union + 4].copy_from_slice(&(value.round() as i32).to_le_bytes());
        }
        PARAM_FIXED_SLIDER => {
            let fixed = value * 65536.0;
            if fixed < i32::MIN as f64 || fixed > i32::MAX as f64 {
                return Err(ClassicError::Input(format!(
                    "fixed-slider value is outside 16.16 range: {value}"
                )));
            }
            definition[union..union + 4].copy_from_slice(&(fixed.round() as i32).to_le_bytes());
        }
        PARAM_CHECKBOX => {
            let checked = i32::from(value != 0.0);
            definition[union..union + 4].copy_from_slice(&checked.to_le_bytes());
        }
        PARAM_FLOAT_SLIDER => {
            definition[union..union + 8].copy_from_slice(&value.to_le_bytes());
        }
        _ => {
            return Err(ClassicError::Input(format!(
                "parameter type {param_type} is not yet editable"
            )));
        }
    }
    Ok(())
}

pub(super) fn color_descriptor(
    definition: &[u8],
    param_type: i32,
) -> (Option<[u8; 4]>, Option<[u8; 4]>) {
    if param_type != PARAM_COLOR {
        return (None, None);
    }
    let union = abi::PARAM_U_OFFSET;
    let default = definition[union + abi::PF_PIXEL_SIZE..union + abi::PF_PIXEL_SIZE * 2]
        .try_into()
        .expect("PF color default is four bytes");
    // AE materializes `dephault` into `value` before the first render. Report
    // that effective initial state rather than the add-param scratch bytes.
    (Some(default), Some(default))
}

pub(super) fn component_descriptor(
    definition: &[u8],
    param_type: i32,
) -> (Option<Vec<f64>>, Option<Vec<f64>>) {
    let union = abi::PARAM_U_OFFSET;
    let defaults = match param_type {
        PARAM_ANGLE => vec![read_i32(definition, union + ANGLE_DEFAULT_OFFSET) as f64 / 65536.0],
        PARAM_POINT => vec![
            read_i32(definition, union + POINT_DEFAULT_X_OFFSET) as f64 / 65536.0,
            read_i32(definition, union + POINT_DEFAULT_Y_OFFSET) as f64 / 65536.0,
        ],
        PARAM_POINT3D => (0..3)
            .map(|component| read_f64(definition, union + POINT3D_DEFAULT_OFFSET + component * 8))
            .collect(),
        _ => return (None, None),
    };
    (Some(defaults.clone()), Some(defaults))
}

pub(super) fn numeric_descriptor(
    definition: &[u8],
    param_type: i32,
) -> (
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<i16>,
) {
    let union = abi::PARAM_U_OFFSET;
    match param_type {
        PARAM_SLIDER => (
            Some(read_i32(definition, union + abi::SLIDER_DEFAULT_OFFSET) as f64),
            Some(read_i32(definition, union + abi::SLIDER_VALID_MIN_OFFSET) as f64),
            Some(read_i32(definition, union + abi::SLIDER_VALID_MAX_OFFSET) as f64),
            Some(read_i32(definition, union + abi::SLIDER_SLIDER_MIN_OFFSET) as f64),
            Some(read_i32(definition, union + abi::SLIDER_SLIDER_MAX_OFFSET) as f64),
            None,
        ),
        PARAM_FIXED_SLIDER => {
            let fixed = |offset| read_i32(definition, union + offset) as f64 / 65536.0;
            (
                Some(fixed(abi::SLIDER_DEFAULT_OFFSET)),
                Some(fixed(abi::SLIDER_VALID_MIN_OFFSET)),
                Some(fixed(abi::SLIDER_VALID_MAX_OFFSET)),
                Some(fixed(abi::SLIDER_SLIDER_MIN_OFFSET)),
                Some(fixed(abi::SLIDER_SLIDER_MAX_OFFSET)),
                Some(read_i16(definition, union + FIXED_SLIDER_PRECISION_OFFSET)),
            )
        }
        PARAM_CHECKBOX => (
            Some(if definition[union + abi::CHECKBOX_DEFAULT_OFFSET] != 0 {
                1.0
            } else {
                0.0
            }),
            Some(0.0),
            Some(1.0),
            Some(0.0),
            Some(1.0),
            None,
        ),
        PARAM_POPUP => {
            let choices = read_i16(definition, union + abi::POPUP_NUM_CHOICES_OFFSET) as f64;
            (
                Some(read_i16(definition, union + abi::POPUP_DEFAULT_OFFSET) as f64),
                Some(1.0),
                Some(choices),
                Some(1.0),
                Some(choices),
                None,
            )
        }
        PARAM_FLOAT_SLIDER => (
            Some(read_f32(definition, union + abi::FLOAT_SLIDER_DEFAULT_OFFSET) as f64),
            Some(read_f32(definition, union + abi::FLOAT_SLIDER_VALID_MIN_OFFSET) as f64),
            Some(read_f32(definition, union + abi::FLOAT_SLIDER_VALID_MAX_OFFSET) as f64),
            Some(read_f32(definition, union + abi::FLOAT_SLIDER_SLIDER_MIN_OFFSET) as f64),
            Some(read_f32(definition, union + abi::FLOAT_SLIDER_SLIDER_MAX_OFFSET) as f64),
            Some(read_i16(
                definition,
                union + abi::FLOAT_SLIDER_PRECISION_OFFSET,
            )),
        ),
        _ => (None, None, None, None, None, None),
    }
}
