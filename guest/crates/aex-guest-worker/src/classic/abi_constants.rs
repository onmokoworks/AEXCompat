use aex_abi::x86_64_windows as abi;

use crate::backend::GuestEngine;
pub(super) const CMD_GLOBAL_SETUP: u64 = abi::PF_CMD_GLOBAL_SETUP as u64;
pub(super) const CMD_GLOBAL_SETDOWN: u64 = abi::PF_CMD_GLOBAL_SETDOWN as u64;
pub(super) const CMD_PARAMS_SETUP: u64 = abi::PF_CMD_PARAMS_SETUP as u64;
pub(super) const CMD_SEQUENCE_SETUP: u64 = abi::PF_CMD_SEQUENCE_SETUP as u64;
pub(super) const CMD_SEQUENCE_SETDOWN: u64 = abi::PF_CMD_SEQUENCE_SETDOWN as u64;
pub(super) const CMD_FRAME_SETUP: u64 = abi::PF_CMD_FRAME_SETUP as u64;
pub(super) const CMD_RENDER: u64 = abi::PF_CMD_RENDER as u64;
pub(super) const CMD_FRAME_SETDOWN: u64 = abi::PF_CMD_FRAME_SETDOWN as u64;
pub(super) const CMD_USER_CHANGED_PARAM: u64 = abi::PF_CMD_USER_CHANGED_PARAM as u64;
pub(super) const CMD_SMART_PRE_RENDER: u64 = abi::PF_CMD_SMART_PRE_RENDER as u64;
pub(super) const CMD_SMART_RENDER: u64 = abi::PF_CMD_SMART_RENDER as u64;
pub(super) const CMD_SMART_RENDER_GPU: u64 = abi::PF_CMD_SMART_RENDER_GPU as u64;
pub(super) const CMD_GPU_DEVICE_SETUP: u64 = abi::PF_CMD_GPU_DEVICE_SETUP as u64;
pub(super) const CMD_GPU_DEVICE_SETDOWN: u64 = abi::PF_CMD_GPU_DEVICE_SETDOWN as u64;
pub(super) const CMD_ARBITRARY_CALLBACK: u64 = abi::PF_CMD_ARBITRARY_CALLBACK as u64;
// PF_LayerDef origin fields are absent from aex-abi; mirrored by the native world facade.
pub(super) const LAYER_ORIGIN_X_OFFSET: usize = 104;
pub(super) const LAYER_ORIGIN_Y_OFFSET: usize = 108;
// PF_ParamType discriminants are not emitted by aex-abi.
pub const PARAM_LAYER: i32 = 0;
pub(super) const PARAM_SLIDER: i32 = 1;
pub(super) const PARAM_FIXED_SLIDER: i32 = 2;
pub(crate) const PARAM_ANGLE: i32 = 3;
pub(super) const PARAM_CHECKBOX: i32 = 4;
pub(crate) const PARAM_COLOR: i32 = 5;
pub(crate) const PARAM_POINT: i32 = 6;
pub(crate) const PARAM_POINT3D: i32 = 18;
pub(super) const PARAM_POPUP: i32 = 7;
pub(super) const PARAM_FLOAT_SLIDER: i32 = 10;
pub(super) const PARAM_ARBITRARY_DATA: i32 = 11;
pub(super) const ARBITRARY_DEFAULT_HANDLE_OFFSET: usize = abi::ARBITRARY_DEFAULT_OFFSET;
pub(super) const ARBITRARY_VALUE_HANDLE_OFFSET: usize = abi::ARBITRARY_VALUE_OFFSET;
pub(super) const ARBITRARY_REFCON_OFFSET: usize = abi::ARBITRARY_REFCON_OFFSET;
/// `PF_ArbParamsExtra`: `which_function` at 0, then the per-function union
/// (`id` at 4, `refconPV` at 8, source handle at 16, destination handle
/// pointer at 24). The host keeps the COPY destination cell inside the same
/// scratch block, after the union.
pub(super) const ARBITRARY_EXTRA_BYTES: usize = abi::PF_ARB_PARAMS_EXTRA_SIZE;
pub(super) const ARBITRARY_EXTRA_ID_OFFSET: usize = abi::ARB_EXTRA_ID_OFFSET;
pub(super) const ARBITRARY_EXTRA_REFCON_OFFSET: usize = abi::ARB_COPY_REFCON_OFFSET;
pub(super) const ARBITRARY_EXTRA_HANDLE_OFFSET: usize = abi::ARB_COPY_SOURCE_OFFSET;
pub(super) const ARBITRARY_EXTRA_DESTINATION_POINTER_OFFSET: usize =
    abi::ARB_COPY_DESTINATION_OFFSET;
// Host-owned scratch cell, not a PF_ArbParamsExtra field.
pub(super) const ARBITRARY_EXTRA_DESTINATION_CELL_OFFSET: usize = 32;
// Arbitrary callback selectors are not emitted by aex-abi.
pub(super) const ARBITRARY_DISPOSE_FUNC: i32 = 1;
pub(super) const ARBITRARY_COPY_FUNC: i32 = 2;
// Parameter fields absent from aex-abi (relative to the parameter union).
pub(super) const LAYER_DEFAULT_OFFSET: usize = 116;
pub(super) const ANGLE_DEFAULT_OFFSET: usize = 4;
pub(super) const POINT_DEFAULT_X_OFFSET: usize = 12;
pub(super) const POINT_DEFAULT_Y_OFFSET: usize = 16;
pub(super) const POINT_VALUE_X_OFFSET: usize = 0;
pub(super) const POINT_VALUE_Y_OFFSET: usize = 4;
pub(super) const POINT3D_DEFAULT_OFFSET: usize = 24;
pub(super) const FIXED_SLIDER_PRECISION_OFFSET: usize = 88;
// SPBasicSuite layout and the second pre-render callback are not emitted by aex-abi.
pub(super) const SP_BASIC_SUITE_BYTES: usize = 64;
pub(super) const SP_BASIC_ACQUIRE_SUITE_OFFSET: usize = 0;
pub(super) const SP_BASIC_RELEASE_SUITE_OFFSET: usize = 8;
pub(super) const PRE_CALLBACKS_GUID_MIX_IN_PTR_OFFSET: usize = 8;
// PF_InData.version is two i16 words; aex-abi only emits the enclosing field.
pub(super) const VERSION_SUBVERS_OFFSET: usize = 2;
pub(super) const CLEANUP_GUEST_ERROR: i32 = -40;
pub(super) const OUTPUT_GUARD_BYTES: usize = 64;
pub(super) const OUTPUT_GUARD_PATTERN: u8 = 0xa5;
pub(crate) const MAX_FAILURE_TEXT_BYTES: usize = 1024;
pub(crate) const MAX_FAILURE_SUITE_REQUEST_BYTES: usize = 256;
pub(super) const MAX_FAILURE_SUITE_REQUESTS: usize = 64;
pub(super) const MAX_FAILURE_UNSUPPORTED_SUITE_CALLS: usize = 64;
pub(crate) const MAX_FAILURE_CRASH_SNAPSHOT_BYTES: usize = 8 * 1024;
pub const MAX_RENDER_WIDTH: u32 = 3840;
pub const MAX_RENDER_HEIGHT: u32 = 2160;

fn write_ansi_numeric_callbacks(engine: &GuestEngine<'static>, utility_bytes: &mut [u8]) {
    for (offset, callback) in [
        (
            abi::UTILS_ANSI_ATAN_OFFSET,
            engine.ansi_atan_callback_address(),
        ),
        (
            abi::UTILS_ANSI_ATAN2_OFFSET,
            engine.ansi_atan2_callback_address(),
        ),
        (
            abi::UTILS_ANSI_CEIL_OFFSET,
            engine.ansi_ceil_callback_address(),
        ),
        (
            abi::UTILS_ANSI_COS_OFFSET,
            engine.ansi_cos_callback_address(),
        ),
        (
            abi::UTILS_ANSI_EXP_OFFSET,
            engine.ansi_exp_callback_address(),
        ),
        (
            abi::UTILS_ANSI_FABS_OFFSET,
            engine.ansi_fabs_callback_address(),
        ),
        (
            abi::UTILS_ANSI_FLOOR_OFFSET,
            engine.ansi_floor_callback_address(),
        ),
        (
            abi::UTILS_ANSI_FMOD_OFFSET,
            engine.ansi_fmod_callback_address(),
        ),
        (
            abi::UTILS_ANSI_HYPOT_OFFSET,
            engine.ansi_hypot_callback_address(),
        ),
        (
            abi::UTILS_ANSI_LOG_OFFSET,
            engine.ansi_log_callback_address(),
        ),
        (
            abi::UTILS_ANSI_LOG10_OFFSET,
            engine.ansi_log10_callback_address(),
        ),
        (
            abi::UTILS_ANSI_POW_OFFSET,
            engine.ansi_pow_callback_address(),
        ),
        (
            abi::UTILS_ANSI_SIN_OFFSET,
            engine.ansi_sin_callback_address(),
        ),
        (
            abi::UTILS_ANSI_SQRT_OFFSET,
            engine.ansi_sqrt_callback_address(),
        ),
        (
            abi::UTILS_ANSI_TAN_OFFSET,
            engine.ansi_tan_callback_address(),
        ),
        (
            abi::UTILS_ANSI_ASIN_OFFSET,
            engine.ansi_asin_callback_address(),
        ),
        (
            abi::UTILS_ANSI_ACOS_OFFSET,
            engine.ansi_acos_callback_address(),
        ),
    ] {
        write_u64(utility_bytes, offset, callback);
    }
}

pub(crate) fn build_utility_callbacks(engine: &GuestEngine<'static>) -> Vec<u8> {
    let mut utility_bytes = vec![0u8; abi::PF_UTIL_CALLBACKS_SIZE];
    for (offset, callback) in [
        (
            abi::UTILS_SUBPIXEL_SAMPLE_OFFSET,
            engine.subpixel_sample8_callback_address(),
        ),
        (
            abi::UTILS_AREA_SAMPLE_OFFSET,
            engine.area_sample8_callback_address(),
        ),
        (
            abi::UTILS_TRANSFER_RECT_OFFSET,
            engine.transfer_rect8_callback_address(),
        ),
        (
            abi::UTILS_ANSI_STRCPY_OFFSET,
            engine.ansi_strcpy_callback_address(),
        ),
        (
            abi::UTILS_ANSI_SPRINTF_OFFSET,
            engine.ansi_sprintf_callback_address(),
        ),
        (abi::UTILS_COPY_OFFSET, engine.copy_callback_address()),
        (abi::UTILS_BLEND_OFFSET, engine.blend_callback_address()),
        (abi::UTILS_FILL_OFFSET, engine.fill8_callback_address()),
        (
            abi::UTILS_NEW_WORLD_OFFSET,
            engine.new_world8_callback_address(),
        ),
        (
            abi::UTILS_DISPOSE_WORLD_OFFSET,
            engine.dispose_world_callback_address(),
        ),
        (
            abi::UTILS_GET_CALLBACK_ADDR_OFFSET,
            engine.get_callback_addr_callback_address(),
        ),
        (
            abi::UTILS_ITERATE_OFFSET,
            engine.iterate8_callback_address(),
        ),
        (
            abi::UTILS_ITERATE_ORIGIN_OFFSET,
            engine.iterate8_origin_callback_address(),
        ),
        (
            abi::UTILS_ITERATE16_OFFSET,
            engine.iterate16_callback_address(),
        ),
        (
            abi::UTILS_HOST_NEW_HANDLE_OFFSET,
            engine.new_handle_callback_address(),
        ),
        (
            abi::UTILS_HOST_LOCK_HANDLE_OFFSET,
            engine.lock_handle_callback_address(),
        ),
        (
            abi::UTILS_HOST_UNLOCK_HANDLE_OFFSET,
            engine.unlock_handle_callback_address(),
        ),
        (
            abi::UTILS_HOST_DISPOSE_HANDLE_OFFSET,
            engine.dispose_handle_callback_address(),
        ),
        (
            abi::UTILS_HOST_GET_HANDLE_SIZE_OFFSET,
            engine.handle_size_callback_address(),
        ),
        (
            abi::UTILS_HOST_RESIZE_HANDLE_OFFSET,
            engine.resize_handle_callback_address(),
        ),
    ] {
        write_u64(&mut utility_bytes, offset, callback);
    }
    write_ansi_numeric_callbacks(engine, &mut utility_bytes);
    utility_bytes
}

pub(crate) fn build_interact_callbacks(
    engine: &GuestEngine<'static>,
) -> [u8; abi::PF_INTERACT_CALLBACKS_SIZE] {
    let mut callbacks = [0u8; abi::PF_INTERACT_CALLBACKS_SIZE];
    for offset in abi::INPUT_CALLBACK_OFFSETS {
        write_u64(&mut callbacks, offset, engine.poison_callback_address());
    }
    for (offset, callback) in [
        (
            abi::INTER_ADD_PARAM_OFFSET,
            engine.add_param_callback_address(),
        ),
        (
            abi::INTER_REGISTER_UI_OFFSET,
            engine.register_ui_callback_address(),
        ),
        (
            abi::INTER_CHECKOUT_PARAM_OFFSET,
            engine.checkout_param_callback_address(),
        ),
        (
            abi::INTER_CHECKIN_PARAM_OFFSET,
            engine.checkin_param_callback_address(),
        ),
        (abi::INTER_ABORT_OFFSET, engine.noop_callback_address()),
        (abi::INTER_PROGRESS_OFFSET, engine.noop_callback_address()),
        (
            abi::INTER_RESERVED_0_OFFSET,
            engine.extended_alloc_callback_address(),
        ),
        (
            abi::INTER_RESERVED_1_OFFSET,
            engine.extended_lookup_callback_address(),
        ),
        (
            abi::INTER_RESERVED_2_OFFSET,
            engine.extended_free_callback_address(),
        ),
    ] {
        write_u64(&mut callbacks, offset, callback);
    }
    callbacks
}

pub(super) fn write_i16(bytes: &mut [u8], offset: usize, value: i16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

pub(super) fn write_i32(bytes: &mut [u8], offset: usize, value: i32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

pub(super) fn write_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

pub(super) fn write_u64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

pub(super) fn write_rect(bytes: &mut [u8], offset: usize, width: u32, height: u32) {
    write_rect_values(bytes, offset, [0, 0, width as i32, height as i32]);
}

pub(super) fn write_rect_values(bytes: &mut [u8], offset: usize, rect: [i32; 4]) {
    write_i32(bytes, offset, rect[0]);
    write_i32(bytes, offset + 4, rect[1]);
    write_i32(bytes, offset + 8, rect[2]);
    write_i32(bytes, offset + 12, rect[3]);
}

pub(super) fn read_i32(bytes: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

pub(super) fn read_i16(bytes: &[u8], offset: usize) -> i16 {
    i16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

pub(super) fn read_f32(bytes: &[u8], offset: usize) -> f32 {
    f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

pub(super) fn read_f64(bytes: &[u8], offset: usize) -> f64 {
    f64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

pub(super) fn read_u64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

pub(super) fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

pub(super) fn populate_frame_context(
    input: &mut [u8],
    width: u32,
    height: u32,
    current_time: i32,
    time_step: i32,
    total_time: i32,
    time_scale: u32,
) {
    write_i32(input, abi::IN_WIDTH_OFFSET, width as i32);
    write_i32(input, abi::IN_HEIGHT_OFFSET, height as i32);
    write_i32(input, abi::IN_CURRENT_TIME_OFFSET, current_time);
    write_i32(input, abi::IN_TIME_STEP_OFFSET, time_step);
    write_i32(input, abi::IN_TOTAL_TIME_OFFSET, total_time);
    write_i32(input, abi::IN_LOCAL_TIME_STEP_OFFSET, time_step);
    write_u32(input, abi::IN_TIME_SCALE_OFFSET, time_scale);
    write_rect(input, abi::IN_EXTENT_HINT_OFFSET, width, height);
    crate::geometry::input(input);
}
