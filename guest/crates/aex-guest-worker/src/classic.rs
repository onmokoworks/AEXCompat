mod abi_constants;
mod arbitrary;
#[cfg(any(not(feature = "native-carrier"), not(target_os = "macos")))]
#[path = "classic_ui.rs"]
mod classic_ui;
mod diagnostics;
mod params;
mod render;
mod session;
mod smartfx;
#[cfg(test)]
mod tests;

use aex_abi::x86_64_windows as abi;
use std::collections::BTreeMap;

use crate::backend::GuestEngine;
use crate::gpu_lifecycle::GpuRenderDiagnostic;

#[cfg(any(not(feature = "native-carrier"), not(target_os = "macos")))]
use abi_constants::{
    ARBITRARY_DEFAULT_HANDLE_OFFSET, ARBITRARY_REFCON_OFFSET, ARBITRARY_VALUE_HANDLE_OFFSET,
    PARAM_ARBITRARY_DATA, PARAM_CHECKBOX, PARAM_FIXED_SLIDER, PARAM_FLOAT_SLIDER, PARAM_POPUP,
    PARAM_SLIDER, read_i16, read_i32, read_u32, read_u64, write_i32, write_u32, write_u64,
};
use arbitrary::ArbitraryValue;
#[cfg(any(not(feature = "native-carrier"), not(target_os = "macos")))]
use diagnostics::selector_guest_error;
#[cfg(any(not(feature = "native-carrier"), not(target_os = "macos")))]
use params::materialize_default;
use render::FrameResources;

pub(crate) use abi_constants::{
    MAX_FAILURE_CRASH_SNAPSHOT_BYTES, MAX_FAILURE_SUITE_REQUEST_BYTES, MAX_FAILURE_TEXT_BYTES,
    PARAM_ANGLE, PARAM_COLOR, PARAM_POINT, PARAM_POINT3D, build_interact_callbacks,
    build_utility_callbacks,
};
pub use abi_constants::{MAX_RENDER_HEIGHT, MAX_RENDER_WIDTH, PARAM_LAYER};
#[cfg(any(not(feature = "native-carrier"), not(target_os = "macos")))]
pub use classic_ui::UiEvent;
pub use diagnostics::{
    ClassicError, FailureReport, ResidentCloseReport, ResidentFailureDiagnostic,
};
pub use params::{
    AppliedParameter, ParameterReport, ParameterUiState, ParameterValue, UserChangedReport,
};
pub use render::RenderReport;
pub use session::{ResidentLayer, ResidentWorldDump, ResidentWorldLayout, SetupReport};
pub struct ClassicHost {
    engine: GuestEngine<'static>,
    entry: u64,
    input: u64,
    output: u64,
    trace_output_pixel: Option<[u32; 2]>,
    setup_report: Option<SetupReport>,
    global_active: bool,
    sequence_active: bool,
    frame_resources: Option<FrameResources>,
    ui_drags: BTreeMap<u64, (usize, [u8; abi::DO_CLICK_CONTINUE_REFCON_SIZE])>,
    ui_event_extra: Option<u64>,
    ui_contexts: BTreeMap<u64, (u64, i32)>,
    user_changed_extra: Option<u64>,
    arbitrary_extra: Option<u64>,
    arbitrary_values: Vec<ArbitraryValue>,
    resident_frames: u64,
    resident_frame_setdown_error: i32,
    last_gpu_diagnostic: GpuRenderDiagnostic,
    expected_output_header: Option<Vec<u8>>,
    negotiated_buffer: Option<(u64, usize)>,
}
