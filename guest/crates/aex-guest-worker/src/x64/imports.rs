//! Win64 import emulation, organized by domain.
//!
//! Re-exports keep the existing x64 import API stable; implementations live in
//! private submodules with explicit dependencies and restricted visibility.

mod advapi_registry;
mod com_ole;
mod crt;
mod dispatch;
mod environment;
mod files;
mod helpers;
mod install;
mod kernel32;
mod libraries;
mod memory;
mod network;
mod string_locale;
mod sync_tls;
mod threads;
mod time;
mod user_shell;

// Preserve the existing facade, including entry points used only by x64 tests.
#[allow(unused_imports)]
pub(super) use self::{
    crt::{
        CRT_ERRNO_BASE, continue_crt_initterm, emulate_msvcp_exception_ptr, get_guest_crt_errno,
        set_guest_crt_errno,
    },
    dispatch::{
        GpuImportLibrary, LegacyWin64Import, OpenClBridgeSymbol, Win64ImportDispatch,
        canonical_import_trace_label, dispatch_win64_import, normalize_import_library_name,
    },
    environment::{
        deterministic_guest_environment_entries, deterministic_guest_environment_value,
        emulate_get_environment_variable_a, emulate_get_environment_variable_w,
        environment_strings_range,
    },
    files::{
        emulate_create_file_w, emulate_find_first_file_ex_w, emulate_get_console_mode,
        emulate_get_file_type, emulate_get_std_handle, trim_leading_crt_mode_spaces,
        valid_fopen_mode,
    },
    helpers::{MAX_WIN64_IMPORT_ARGUMENTS, guest_range_has_permission, read_win64_import_argument},
    install::install_win64_import,
    kernel32::{
        emulate_get_command_line_a, emulate_get_command_line_w, emulate_get_startup_info_w,
        emulate_get_system_info, emulate_process_prng, emulate_raise_exception,
        emulate_rtl_capture_context, emulate_set_thread_error_mode,
    },
    libraries::{emulate_load_library_a, emulate_load_library_ex_w},
    memory::{allocate_process_heap_region, free_process_heap_region},
    network::{
        MAX_WINDOWS_SOCKET_STARTUPS, WINDOWS_WSAEFAULT, WINDOWS_WSAEPROCLIM,
        WINDOWS_WSANOTINITIALISED, WINDOWS_WSAVERNOTSUPPORTED, release_guest_hostent,
        serialize_guest_hostent, store_guest_hostent,
    },
    string_locale::{CrtAsciiClass, emulate_get_cp_info, encode_shift_jis_with_default},
    sync_tls::{
        continue_fls_free, emulate_fls, emulate_initialize_slist_head, emulate_tls,
        install_dynamic_windows_import_callbacks, install_windows_condition_variable_callbacks,
        record_windows_address_waiter,
    },
    threads::{continue_windows_thread, emulate_create_thread, restore_windows_thread_context},
    time::{
        crt_time64_seconds, emulate_get_system_time_as_file_time,
        emulate_query_performance_counter, emulate_query_performance_frequency, format_crt_ctime,
        windows_filetime,
    },
};
