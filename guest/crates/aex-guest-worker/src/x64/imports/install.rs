//! Install guest import stubs and bind each operation to its emulator.

use super::advapi_registry::{
    emulate_get_user_name, emulate_initialize_security_descriptor, emulate_reg_close_key,
    emulate_reg_create_key_ex_a, emulate_reg_open_key_ex_a, emulate_registry_value_a,
    emulate_set_security_descriptor_dacl,
};
use super::com_ole::{guest_com_create_instance, guest_com_lifecycle, guest_com_security};
use super::crt::{
    emulate_crt_initterm, emulate_crt_onexit, emulate_crt_set_terminate,
    emulate_msvcp_exception_ptr, guest_errno_pointer,
};
use super::dispatch::{
    LegacyWin64Import, Win64ImportDispatch, dispatch_win64_import, normalize_import_library_name,
};
use super::environment::{
    emulate_crt_getenv, emulate_dupenv_s, emulate_expand_environment_strings_a,
    emulate_free_environment_strings_w, emulate_get_environment_strings_w,
    emulate_get_environment_variable_a, emulate_get_environment_variable_w,
};
use super::files::{
    emulate_create_file_w, emulate_find_first_file_ex_w, emulate_fopen_s, emulate_get_console_mode,
    emulate_get_file_type, emulate_get_std_handle, emulate_nt_write_file,
};
use super::helpers::read_win64_import_argument;
use super::kernel32::{
    emulate_get_command_line_a, emulate_get_command_line_w, emulate_get_process_affinity_mask,
    emulate_get_startup_info_w, emulate_get_system_info, emulate_get_version_ex_a,
    emulate_is_processor_feature_present, emulate_output_debug_string_a, emulate_process_prng,
    emulate_raise_exception, emulate_rtl_capture_context, emulate_rtl_pc_to_file_header,
    emulate_set_thread_error_mode, emulate_verify_version_info_a, emulate_windows_last_error,
};
use super::libraries::{
    emulate_free_library, emulate_get_module_file_name_w, emulate_get_module_handle_a,
    emulate_get_module_handle_ex_a, emulate_get_module_handle_ex_w, emulate_get_module_handle_w,
    emulate_get_proc_address, emulate_load_library_a, emulate_load_library_ex_a,
    emulate_load_library_ex_w, emulate_load_library_w,
};
use super::memory::{
    emulate_private_heap_lifecycle, emulate_process_heap, emulate_windows_pointer_encoding,
};
use super::network::{
    emulate_gethostname, emulate_wsa_cleanup, emulate_wsa_startup, guest_gethostbyname,
};
use super::string_locale::{
    emulate_get_cp_info, emulate_get_string_type_w, emulate_lc_map_string_w, emulate_mbsupr_s,
    emulate_multi_byte_to_wide_char, emulate_secure_string_copy, emulate_strcat_s,
    emulate_strncpy_s, emulate_wide_char_to_multi_byte,
};
use super::sync_tls::{
    emulate_fls, emulate_fls_free, emulate_initialize_slist_head, emulate_tls,
    emulate_wait_on_address, emulate_wake_by_address, emulate_wake_by_address_all,
    emulate_windows_condition_variable_srw, emulate_windows_critical_section,
    emulate_windows_srw_lock,
};
use super::threads::{
    emulate_create_thread, emulate_resume_thread, emulate_switch_to_thread,
    emulate_windows_thread_lifecycle, fail_windows_thread_callback, guest_exit_thread,
};
use super::time::{
    emulate_crt_ftime64, emulate_crt_localtime64, emulate_crt_time64,
    emulate_get_system_time_as_file_time, emulate_query_performance_counter,
    emulate_query_performance_frequency,
};
use super::user_shell::{
    describe_unavailable_shell_execute, emulate_get_system_metrics, emulate_sh_get_folder_path_a,
    emulate_sh_get_special_folder_path_a,
};
use crate::x64::acl::{acl_read, emulate_windows_acl};
use crate::x64::callbacks::{
    deterministic_i32_stub, deterministic_import_i32, deterministic_u64_stub,
    emulate_crt_aligned_free, emulate_crt_aligned_malloc, emulate_crt_atoi, emulate_crt_free,
    emulate_crt_malloc, emulate_crt_memchr, emulate_crt_memcmp, emulate_crt_memory_copy,
    emulate_crt_realloc, emulate_crt_strcat, emulate_crt_strchr, emulate_crt_strcmp,
    emulate_crt_strcpy, emulate_crt_strdup, emulate_crt_strerror, emulate_crt_stricmp,
    emulate_crt_strlen, emulate_crt_strncat, emulate_crt_strncmp, emulate_crt_strrchr,
    emulate_crt_strstr, emulate_crt_strtod, emulate_crt_strtof, emulate_crt_strtol,
    emulate_crt_strtoul, emulate_crt_wcstombs, emulate_fdclass, emulate_memset,
    emulate_message_box, emulate_msvcp_mutex_destroy, emulate_msvcp_mutex_init,
    emulate_msvcp_mutex_lock, emulate_msvcp_mutex_unlock, emulate_rt_dynamic_cast,
    emulate_stdio_common_vsnprintf_s, emulate_stdio_common_vsprintf,
    emulate_stdio_common_vsprintf_s, emulate_stdio_common_vsscanf, emulate_strncpy,
    emulate_vcomp_for_dynamic_init, emulate_vcomp_for_dynamic_next,
    emulate_vcomp_for_static_simple_init, emulate_vcomp_fork, emulate_vcomp_set_num_threads,
    emulate_vcruntime_exception_copy, emulate_vcruntime_exception_destroy,
    emulate_windows_hook_api, emulate_windows_timer_api, install_atan2f_import,
    install_double_binary_import, install_double_import, install_float_binary_import,
    install_float_import, install_floorf_import, install_fmodf_import, install_log2f_import,
    install_lround_import, install_lroundf_import, install_roundf_import,
    install_unsupported_import_trap,
};
use crate::x64::environment::{
    emulate_crt_putenv, emulate_crt_putenv_s, emulate_crt_wenviron, emulate_crt_wgetenv,
};
use crate::x64::files::{
    create_guest_directory, emulate_acrt_iob_func, emulate_crt_descriptor,
    emulate_crt_stream_position, emulate_fopen, emulate_fsopen, emulate_get_stream_buffer_pointers,
    emulate_guest_file_search, emulate_guest_stdio, emulate_wfopen, emulate_wfsopen,
    finish_guest_stdio, guest_file_attributes_ex, guest_fullpath, guest_rename, guest_stat64i32,
    guest_volume_information, set_guest_file_attributes_a,
};
use crate::x64::iterate_and_suites::emulate_cxx_throw_exception;
use crate::x64::lockit::{
    emulate_crt_locale_lock, emulate_crt_locale_names, emulate_crt_locale_object,
    emulate_crt_localeconv, emulate_crt_pctype, emulate_crt_setlocale,
    emulate_crt_time_locale_names, emulate_crt_time_names, emulate_crt_wide_time_names,
    emulate_global_memory_status_ex, emulate_init_once, emulate_msvcp_codecvt,
    emulate_msvcp_lockit,
};
use crate::x64::mutex::emulate_windows_kernel_object;
use crate::x64::network::{
    guest_freeaddrinfo_local, guest_get_adapters_addresses, guest_get_adapters_info,
    guest_getaddrinfo_local, guest_inet_ntop,
};
use crate::x64::opencl_imports::install_opencl_import_bridge;
use crate::x64::printf::guest_wsprintf_a;
use crate::x64::sid::emulate_windows_sid;
use crate::x64::types::GuestState;
use crate::x64::windows_files::{
    finish_windows_file_api, guest_create_file, guest_windows_file_io,
};
use crate::x64::{
    GuestError, HOST_ENVIRONMENT_VALUE, PROCESS_HEAP_HANDLE, RegisterX86, Unicorn, uc,
};

pub(in crate::x64) fn install_win64_import(
    unicorn: &mut Unicorn<'static, GuestState>,
    stub: u64,
    library: &str,
    symbol: &str,
) -> Result<Win64ImportDispatch, GuestError> {
    let dispatch = dispatch_win64_import(library, symbol);
    match dispatch {
        Win64ImportDispatch::LegacyImplemented(implementation) => {
            match implementation {
                LegacyWin64Import::Malloc => {
                    uc("write malloc return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install malloc import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_malloc(unicorn, false);
                        }),
                    )?;
                }
                LegacyWin64Import::Realloc => {
                    uc("write realloc return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install realloc import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_realloc(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::Calloc => {
                    uc("write calloc return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install calloc import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_malloc(unicorn, true);
                        }),
                    )?;
                }
                LegacyWin64Import::Free => {
                    uc("write free return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install free import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_free(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtStrdup => {
                    uc("write _strdup return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _strdup import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_strdup(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtStricmp => {
                    uc("write _stricmp return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _stricmp import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_stricmp(unicorn, false);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtStrnicmpLocale => {
                    uc("write _strnicmp_l return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _strnicmp_l import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_stricmp(unicorn, true);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtIsSpace => {
                    uc("write isspace return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install isspace import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = (|| -> Result<u64, String> {
                                let input = read_win64_import_argument(unicorn, 0)? as u32 as i32;
                                if !(-1..=255).contains(&input) {
                                    return Err(
                                        "isspace input is neither unsigned char nor EOF".into()
                                    );
                                }
                                // CRT starts in the C locale; locale mutation is unsupported.
                                Ok(if matches!(input, 9..=13 | 32) { 8 } else { 0 })
                            })();
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtIsAlnum => {
                    uc("write isalnum return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install isalnum import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = (|| -> Result<u64, String> {
                                let input = read_win64_import_argument(unicorn, 0)? as u32 as i32;
                                if !(-1..=255).contains(&input) {
                                    return Err(
                                        "isalnum input is neither unsigned char nor EOF".into()
                                    );
                                }
                                // CRT starts in the C locale; locale mutation is unsupported.
                                Ok(u64::from(
                                    input >= 0 && (input as u8).is_ascii_alphanumeric(),
                                ))
                            })();
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtAsciiClass(class) => {
                    uc(
                        "write CRT character classification return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install CRT character classification import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            let result = (|| -> Result<u64, String> {
                                let input = read_win64_import_argument(unicorn, 0)? as u32 as i32;
                                if !(-1..=255).contains(&input) {
                                    return Err(format!(
                                        "CRT {class:?} classification input is neither unsigned char nor EOF"
                                    ));
                                }
                                Ok(u64::from(input >= 0 && class.contains(input as u8)))
                            })();
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtToLower => {
                    uc("write tolower return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install tolower import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let input =
                                unicorn.reg_read(RegisterX86::RCX).unwrap_or(u64::MAX) as u32;
                            let result = if (u32::from(b'A')..=u32::from(b'Z')).contains(&input) {
                                input + u32::from(b'a' - b'A')
                            } else {
                                input
                            };
                            let _ = unicorn.reg_write(RegisterX86::RAX, u64::from(result));
                        }),
                    )?;
                }
                LegacyWin64Import::CrtToUpper => {
                    uc("write toupper return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install toupper import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let input =
                                unicorn.reg_read(RegisterX86::RCX).unwrap_or(u64::MAX) as u32;
                            let result = if (u32::from(b'a')..=u32::from(b'z')).contains(&input) {
                                input - u32::from(b'a' - b'A')
                            } else {
                                input
                            };
                            let _ = unicorn.reg_write(RegisterX86::RAX, u64::from(result));
                        }),
                    )?;
                }
                LegacyWin64Import::AlignedMalloc => {
                    uc(
                        "write _aligned_malloc return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install _aligned_malloc import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_aligned_malloc(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::AlignedFree => {
                    uc(
                        "write _aligned_free return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install _aligned_free import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_aligned_free(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::CallNewHandler => {
                    // No new-handler is installed by this bounded host. Returning
                    // zero tells the MSVC allocation path not to retry.
                }
                LegacyWin64Import::AreFileApisAnsi => {
                    uc(
                        "install ANSI file API mode query",
                        unicorn.mem_write(stub, &deterministic_u64_stub(1)),
                    )?;
                }
                LegacyWin64Import::GlobalMemoryStatusEx => {
                    uc(
                        "write GlobalMemoryStatusEx return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GlobalMemoryStatusEx",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_global_memory_status_ex(unicorn);
                        }),
                    )?;
                }
                operation @ (LegacyWin64Import::InitOnceBeginInitialize
                | LegacyWin64Import::InitOnceComplete
                | LegacyWin64Import::InitOnceInitialize) => {
                    uc("write InitOnce return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install InitOnce API",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_init_once(unicorn, operation);
                        }),
                    )?;
                }
                LegacyWin64Import::Strncpy => {
                    uc("write strncpy return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strncpy import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_strncpy(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::Memset => {
                    uc("write memset return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install memset import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_memset(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::MemoryCopy => {
                    uc(
                        "write CRT memory-copy return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install CRT memory-copy import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_memory_copy(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::Fullpath => {
                    uc("write _fullpath return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _fullpath",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = guest_fullpath(unicorn);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::ShellExecuteA => {
                    uc(
                        "write ShellExecuteA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install shell execution diagnostic",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = describe_unavailable_shell_execute(unicorn);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::GetFileAttributesExA
                | LegacyWin64Import::GetFileAttributesExW => {
                    uc(
                        "write file attributes return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install file attributes",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            let result = guest_file_attributes_ex(
                                unicorn,
                                implementation == LegacyWin64Import::GetFileAttributesExW,
                            );
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::Rename => {
                    uc("write rename return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install rename",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = guest_rename(unicorn);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::Stat64i32 | LegacyWin64Import::Wstat64i32 => {
                    uc("write _wstat64i32 return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _wstat64i32",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            let result = guest_stat64i32(
                                unicorn,
                                matches!(implementation, LegacyWin64Import::Wstat64i32),
                            );
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::CoCreateInstance => {
                    uc(
                        "write CoCreateInstance return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install CoCreateInstance",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = guest_com_create_instance(unicorn);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::CoInitializeSecurity => {
                    uc(
                        "write COM security return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install COM security",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = guest_com_security(unicorn);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::CoInitializeEx | LegacyWin64Import::CoUninitialize => {
                    uc(
                        "write COM lifecycle return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    let initialize = implementation == LegacyWin64Import::CoInitializeEx;
                    uc(
                        "install COM lifecycle",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            let result = guest_com_lifecycle(unicorn, initialize);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::GetVolumeInformationA => {
                    uc(
                        "write GetVolumeInformationA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetVolumeInformationA",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = guest_volume_information(unicorn);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::CreateDirectoryA => {
                    uc(
                        "write CreateDirectoryA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install CreateDirectoryA",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = create_guest_directory(unicorn, false);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::CreateDirectoryW => {
                    uc(
                        "write CreateDirectoryW return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install CreateDirectoryW",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = create_guest_directory(unicorn, true);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::SetFileAttributesA => {
                    uc(
                        "write SetFileAttributesA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install SetFileAttributesA",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = set_guest_file_attributes_a(unicorn);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::IsValidAcl => {
                    uc("write IsValidAcl return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install IsValidAcl",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| {
                            let valid = (|| -> Result<bool, String> {
                                let acl = read_win64_import_argument(uc, 0)?;
                                let header = acl_read(uc, acl, 8)?;
                                let size = u16::from_le_bytes([header[2], header[3]]) as usize;
                                if acl % 4 != 0
                                    || !(2..=4).contains(&header[0])
                                    || size < 8
                                    || size % 4 != 0
                                {
                                    return Ok(false);
                                }
                                let bytes = acl_read(uc, acl, size as u64)?;
                                let count = u16::from_le_bytes([header[4], header[5]]);
                                let mut offset = 8;
                                for _ in 0..count {
                                    if offset + 4 > size {
                                        return Ok(false);
                                    }
                                    let length =
                                        u16::from_le_bytes([bytes[offset + 2], bytes[offset + 3]])
                                            as usize;
                                    if length < 4 || length % 4 != 0 || offset + length > size {
                                        return Ok(false);
                                    }
                                    offset += length;
                                }
                                Ok(true)
                            })()
                            .unwrap_or(false);
                            let _ = uc.reg_write(RegisterX86::RAX, u64::from(valid));
                        }),
                    )?;
                }
                LegacyWin64Import::SetNamedSecurityInfoA
                | LegacyWin64Import::SetEntriesInAclA
                | LegacyWin64Import::InitializeAcl
                | LegacyWin64Import::AddAccessAllowedAceEx
                | LegacyWin64Import::LocalFree => {
                    uc("write ACL return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install ACL import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_windows_acl(unicorn, implementation);
                        }),
                    )?;
                }
                LegacyWin64Import::AllocateAndInitializeSid
                | LegacyWin64Import::FreeSid
                | LegacyWin64Import::CreateWellKnownSid => {
                    uc("write SID return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install SID import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_windows_sid(unicorn, implementation);
                        }),
                    )?;
                }
                LegacyWin64Import::RegSetValueExA | LegacyWin64Import::RegQueryValueExA => {
                    uc(
                        "write registry value return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install registry value import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_registry_value_a(unicorn, implementation);
                        }),
                    )?;
                }
                LegacyWin64Import::RegCreateKeyExA => {
                    uc(
                        "write RegCreateKeyExA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install RegCreateKeyExA",
                        unicorn
                            .add_code_hook(stub, stub, |uc, _, _| emulate_reg_create_key_ex_a(uc)),
                    )?;
                }
                LegacyWin64Import::RegOpenKeyExA => {
                    uc(
                        "write RegOpenKeyExA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install RegOpenKeyExA",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_reg_open_key_ex_a(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::RegCloseKey => {
                    uc("write RegCloseKey return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install RegCloseKey",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_reg_close_key(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::Atoi => {
                    uc("write atoi return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install atoi",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| emulate_crt_atoi(uc)),
                    )?;
                }
                LegacyWin64Import::Strtol => {
                    uc("write strtol return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strtol",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| emulate_crt_strtol(uc)),
                    )?;
                }
                LegacyWin64Import::Strtoul => {
                    uc("write strtoul return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strtoul",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| emulate_crt_strtoul(uc)),
                    )?;
                }
                LegacyWin64Import::Strtod => {
                    uc("write strtod return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strtod",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| emulate_crt_strtod(uc)),
                    )?;
                }
                LegacyWin64Import::Strtof => {
                    uc("write strtof return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strtof",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| emulate_crt_strtof(uc)),
                    )?;
                }
                LegacyWin64Import::CrtWcstombs => {
                    uc("write wcstombs return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install wcstombs import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_wcstombs(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::StrRChr => {
                    uc("write strrchr return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strrchr",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| emulate_crt_strrchr(uc)),
                    )?;
                }
                LegacyWin64Import::StrChr => {
                    uc("write strchr return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strchr",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| emulate_crt_strchr(uc)),
                    )?;
                }
                LegacyWin64Import::StrNCat => {
                    uc("write strncat return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strncat",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| emulate_crt_strncat(uc)),
                    )?;
                }
                LegacyWin64Import::StrCat => {
                    uc("write strcat return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strcat",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| emulate_crt_strcat(uc)),
                    )?;
                }
                LegacyWin64Import::StrCpy => {
                    uc("write strcpy return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strcpy import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_strcpy(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtFtime64 => {
                    uc("write _ftime64 return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _ftime64",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| emulate_crt_ftime64(uc)),
                    )?;
                }
                LegacyWin64Import::CrtLocaltime64
                | LegacyWin64Import::CrtCtime64
                | LegacyWin64Import::CrtAsctime => {
                    uc(
                        "write _localtime64 return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install _localtime64",
                        unicorn.add_code_hook(stub, stub, move |uc, _, _| {
                            emulate_crt_localtime64(
                                uc,
                                implementation != LegacyWin64Import::CrtLocaltime64,
                                implementation == LegacyWin64Import::CrtAsctime,
                            )
                        }),
                    )?;
                }
                LegacyWin64Import::CrtTime64 => {
                    uc("write _time64 return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _time64",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_time64(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::StrCmp => {
                    uc("write strcmp return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strcmp",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_strcmp(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::StrNCmp => {
                    uc("write strncmp return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strncmp",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_strncmp(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::StrLen => {
                    uc("write strlen return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strlen import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_strlen(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::StrStr => {
                    uc("write strstr return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strstr import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_strstr(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::MemChr => {
                    uc("write memchr return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install memchr import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_memchr(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::MemCmp => {
                    uc("write memcmp return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install memcmp import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_memcmp(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::StdioVsnprintfS => {
                    uc(
                        "write stdio formatter return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install stdio formatter import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_stdio_common_vsnprintf_s(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::StdioVsscanf => {
                    uc("write vsscanf return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install vsscanf",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_stdio_common_vsscanf(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::StdioVsprintfS => {
                    uc("write vsprintf_s return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install vsprintf_s",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| {
                            emulate_stdio_common_vsprintf_s(uc)
                        }),
                    )?;
                }
                LegacyWin64Import::StdioVsprintf => {
                    uc("write vsprintf return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install vsprintf import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_stdio_common_vsprintf(unicorn);
                        }),
                    )?;
                }
                operation @ (LegacyWin64Import::MsvcpLockitCtor
                | LegacyWin64Import::MsvcpLockitDtor) => {
                    let destroy = operation == LegacyWin64Import::MsvcpLockitDtor;
                    uc("write Lockit return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install Lockit",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_msvcp_lockit(unicorn, destroy);
                        }),
                    )?;
                }
                operation @ (LegacyWin64Import::MsvcpCodecvtIn
                | LegacyWin64Import::MsvcpCodecvtOut) => {
                    let wide_to_narrow = operation == LegacyWin64Import::MsvcpCodecvtOut;
                    uc(
                        "write MSVCP codecvt return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install MSVCP codecvt",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_msvcp_codecvt(unicorn, wide_to_narrow);
                        }),
                    )?;
                }
                LegacyWin64Import::MsvcpMutexInit => {
                    uc("write mutex init return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install mutex init import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_msvcp_mutex_init(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::MsvcpMutexLock => {
                    uc("write mutex lock return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install mutex lock import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_msvcp_mutex_lock(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::MsvcpMutexUnlock => {
                    uc(
                        "write mutex unlock return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install mutex unlock import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_msvcp_mutex_unlock(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::MsvcpMutexDestroy => {
                    uc(
                        "write mutex destroy return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install mutex destroy import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_msvcp_mutex_destroy(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::MsvcpHardwareConcurrency => {
                    uc(
                        "install deterministic hardware concurrency import",
                        unicorn.mem_write(stub, &deterministic_i32_stub(1)),
                    )?;
                }
                LegacyWin64Import::ShGetSpecialFolderPathA => {
                    uc(
                        "write SHGetSpecialFolderPathA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install SHGetSpecialFolderPathA",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_sh_get_special_folder_path_a(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::ShGetFolderPathA => {
                    uc(
                        "write SHGetFolderPathA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install bounded SHGetFolderPathA import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_sh_get_folder_path_a(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::MsvcpExceptionPtrCreate
                | LegacyWin64Import::MsvcpExceptionPtrCopy
                | LegacyWin64Import::MsvcpExceptionPtrAssign
                | LegacyWin64Import::MsvcpExceptionPtrDestroy
                | LegacyWin64Import::MsvcpExceptionPtrCurrentException
                | LegacyWin64Import::MsvcpExceptionPtrRethrow => {
                    uc(
                        "write MSVC exception_ptr return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install MSVC exception_ptr import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_msvcp_exception_ptr(unicorn, implementation);
                        }),
                    )?;
                }
                LegacyWin64Import::VcruntimeExceptionCopy => {
                    uc(
                        "write exception copy return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install exception copy import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_vcruntime_exception_copy(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::VcruntimeExceptionDestroy => {
                    uc(
                        "write exception destroy return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install exception destroy import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_vcruntime_exception_destroy(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::UncaughtExceptions => {
                    // No guest execution occurs during C++ unwinding today:
                    // throws stop emulation or transfer directly to selector
                    // abort. Thus every reachable query has zero in-flight
                    // exceptions. Update this with per-thread state when real
                    // unwinding/catch dispatch is implemented.
                    uc(
                        "install uncaught exception count",
                        unicorn.mem_write(stub, &deterministic_u64_stub(0)),
                    )?;
                }
                LegacyWin64Import::CxxThrowException => {
                    uc("write C++ throw trap", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install C++ throw trap",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_cxx_throw_exception(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::RtDynamicCast => {
                    uc(
                        "write C++ dynamic cast return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install C++ dynamic cast",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_rt_dynamic_cast(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::CopySign => {
                    uc("write copysign return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install copysign",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = (|| -> Result<(), String> {
                                let mut magnitude = unicorn
                                    .reg_read_long(RegisterX86::XMM0)
                                    .map_err(|e| e.to_string())?;
                                let sign = unicorn
                                    .reg_read_long(RegisterX86::XMM1)
                                    .map_err(|e| e.to_string())?;
                                // Copy only the IEEE binary64 sign bit, including NaNs,
                                // signed zeros and subnormals, without FP arithmetic.
                                magnitude[7] = (magnitude[7] & 0x7f) | (sign[7] & 0x80);
                                unicorn
                                    .reg_write_long(RegisterX86::XMM0, &magnitude)
                                    .map_err(|e| e.to_string())
                            })();
                            if let Err(error) = result {
                                if unicorn.get_data().callback_error.is_none() {
                                    unicorn.get_data_mut().callback_error =
                                        Some(format!("copysign registers: {error}"));
                                }
                                let _ = unicorn.emu_stop();
                            }
                        }),
                    )?;
                }
                LegacyWin64Import::Atan2F => {
                    install_atan2f_import(unicorn, stub)?;
                }
                LegacyWin64Import::Cos => {
                    install_double_import(unicorn, stub, "cos", olm_ucrtmath::cos)?;
                }
                LegacyWin64Import::CosF => {
                    install_float_import(unicorn, stub, "cosf", olm_ucrtmath::cosf)?;
                }
                LegacyWin64Import::Ceil => {
                    install_double_import(unicorn, stub, "ceil", f64::ceil)?;
                }
                LegacyWin64Import::CeilF => {
                    install_float_import(unicorn, stub, "ceilf", f32::ceil)?;
                }
                LegacyWin64Import::Exp => {
                    install_double_import(unicorn, stub, "exp", olm_ucrtmath::exp)?;
                }
                LegacyWin64Import::ExpF => {
                    install_float_import(unicorn, stub, "expf", olm_ucrtmath::expf)?;
                }
                LegacyWin64Import::Floor => {
                    install_double_import(unicorn, stub, "floor", f64::floor)?;
                }
                LegacyWin64Import::FloorF => {
                    install_floorf_import(unicorn, stub)?;
                }
                LegacyWin64Import::FmodF => {
                    install_fmodf_import(unicorn, stub)?;
                }
                LegacyWin64Import::FdClass => {
                    uc("write _fdclass return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _fdclass",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_fdclass(unicorn, true);
                        }),
                    )?;
                }
                LegacyWin64Import::DClass => {
                    uc("write _dclass return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _dclass",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_fdclass(unicorn, false);
                        }),
                    )?;
                }
                LegacyWin64Import::LRound => {
                    install_lround_import(unicorn, stub)?;
                }
                LegacyWin64Import::LRoundF => {
                    install_lroundf_import(unicorn, stub)?;
                }
                LegacyWin64Import::Log => {
                    install_double_import(unicorn, stub, "log", f64::ln)?;
                }
                LegacyWin64Import::Log2F => {
                    install_log2f_import(unicorn, stub)?;
                }
                LegacyWin64Import::Round => {
                    install_double_import(unicorn, stub, "round", f64::round)?;
                }
                LegacyWin64Import::RoundF => {
                    install_roundf_import(unicorn, stub)?;
                }
                LegacyWin64Import::PowF => {
                    install_float_binary_import(unicorn, stub, "powf", olm_ucrtmath::powf)?;
                }
                LegacyWin64Import::Pow => {
                    install_double_binary_import(unicorn, stub, "pow", olm_ucrtmath::pow)?;
                }
                LegacyWin64Import::Sin => {
                    install_double_import(unicorn, stub, "sin", olm_ucrtmath::sin)?;
                }
                LegacyWin64Import::SinF => {
                    install_float_import(unicorn, stub, "sinf", olm_ucrtmath::sinf)?;
                }
                LegacyWin64Import::OmpGetMaxThreads => {
                    let value = deterministic_import_i32("omp_get_max_threads")
                        .expect("known deterministic import");
                    uc(
                        "install omp_get_max_threads import",
                        unicorn.mem_write(stub, &deterministic_i32_stub(value)),
                    )?;
                }
                LegacyWin64Import::OmpSetDynamic => {
                    uc(
                        "write omp_set_dynamic return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                    "install omp_set_dynamic import",
                    unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                        let enabled = unicorn.reg_read(RegisterX86::RCX).unwrap_or(u64::MAX);
                        if enabled > 1 {
                            unicorn.get_data_mut().callback_error = Some(format!(
                                "OpenMP dynamic scheduling request {enabled} is invalid; expected 0 or 1"
                            ));
                            let _ = unicorn.emu_stop();
                        } else {
                            // Record the guest policy while retaining the
                            // deterministic single-worker execution model.
                            unicorn.get_data_mut().omp_dynamic_requested = Some(enabled != 0);
                        }
                        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
                    }),
                )?;
                }
                LegacyWin64Import::VcompSetNumThreads => {
                    uc(
                        "write _vcomp_set_num_threads return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install _vcomp_set_num_threads import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_vcomp_set_num_threads(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::VcompFork => {
                    // Marshal captured arguments, then tail-jump into the outlined
                    // worker so it returns directly to the caller.
                    uc(
                        "write _vcomp_fork tail jump",
                        unicorn.mem_write(stub, &[0x41, 0xff, 0xe3]),
                    )?;
                    uc(
                        "install _vcomp_fork import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_vcomp_fork(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::VcompForDynamicInit => {
                    uc(
                        "write _vcomp_for_dynamic_init return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install _vcomp_for_dynamic_init import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_vcomp_for_dynamic_init(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::VcompForDynamicNext => {
                    uc(
                        "write _vcomp_for_dynamic_next return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install _vcomp_for_dynamic_next import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_vcomp_for_dynamic_next(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::VcompForStaticSimpleInit => {
                    uc(
                        "write _vcomp_for_static_simple_init return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install _vcomp_for_static_simple_init import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_vcomp_for_static_simple_init(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::VcompNoOp => {
                    // The worker is deliberately single-threaded, so these
                    // synchronization/end helpers are deterministic no-ops.
                }
                LegacyWin64Import::GetSystemTimeAsFileTime => {
                    uc(
                        "write GetSystemTimeAsFileTime return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetSystemTimeAsFileTime import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_system_time_as_file_time(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetHostname => {
                    uc("write gethostname return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install gethostname",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| emulate_gethostname(uc)),
                    )?;
                }
                LegacyWin64Import::GetUserNameA => {
                    uc(
                        "write GetUserNameA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetUserNameA",
                        unicorn
                            .add_code_hook(stub, stub, |uc, _, _| emulate_get_user_name(uc, false)),
                    )?;
                }
                LegacyWin64Import::GetUserNameW => {
                    uc(
                        "write GetUserNameW return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetUserNameW",
                        unicorn
                            .add_code_hook(stub, stub, |uc, _, _| emulate_get_user_name(uc, true)),
                    )?;
                }
                LegacyWin64Import::GetSystemMetrics => {
                    uc(
                        "write GetSystemMetrics return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetSystemMetrics",
                        unicorn
                            .add_code_hook(stub, stub, |uc, _, _| emulate_get_system_metrics(uc)),
                    )?;
                }
                operation @ (LegacyWin64Import::SetWindowsHookExA
                | LegacyWin64Import::UnhookWindowsHookEx
                | LegacyWin64Import::CallNextHookEx) => {
                    uc(
                        "write Windows hook return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install Windows hook API",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_windows_hook_api(unicorn, operation);
                        }),
                    )?;
                }
                operation @ (LegacyWin64Import::SetTimer | LegacyWin64Import::KillTimer) => {
                    uc(
                        "write Windows timer return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install Windows timer API",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_windows_timer_api(unicorn, operation);
                        }),
                    )?;
                }
                LegacyWin64Import::MessageBox(wide) => {
                    uc("write MessageBox return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install MessageBox",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_message_box(unicorn, wide);
                        }),
                    )?;
                }
                LegacyWin64Import::Beep => {
                    uc("write Beep return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install Beep",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = (|| -> Result<u64, String> {
                                let frequency = read_win64_import_argument(unicorn, 0)?;
                                let duration = read_win64_import_argument(unicorn, 1)?;
                                if !(37..=32_767).contains(&frequency) || duration > u32::MAX as u64
                                {
                                    unicorn.get_data_mut().windows_last_error = 87;
                                    return Ok(0);
                                }
                                Ok(1)
                            })();
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::VerifyVersionInfoA => {
                    uc(
                        "write VerifyVersionInfoA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install VerifyVersionInfoA",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| {
                            emulate_verify_version_info_a(uc)
                        }),
                    )?;
                }
                LegacyWin64Import::VerSetConditionMask => {
                    uc(
                        "write VerSetConditionMask return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install VerSetConditionMask",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| {
                            let result = (|| -> Result<u64, String> {
                                let mask = read_win64_import_argument(uc, 0)?;
                                let types = read_win64_import_argument(uc, 1)? as u32 & 0xff;
                                let condition = read_win64_import_argument(uc, 2)? & 7;
                                Ok(if types == 0 {
                                    mask
                                } else {
                                    mask | (condition << ((31 - types.leading_zeros()) * 3))
                                })
                            })();
                            finish_guest_stdio(uc, result);
                        }),
                    )?;
                }
                LegacyWin64Import::GetVersion => {
                    uc("write GetVersion return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install GetVersion",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| {
                            // Match GetVersionExA's manifest-free NT 6.2 / build 9200 view.
                            let _ = uc.reg_write(RegisterX86::RAX, (9200u64 << 16) | (2 << 8) | 6);
                        }),
                    )?;
                }
                LegacyWin64Import::GetVersionExA => {
                    uc(
                        "write GetVersionExA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetVersionExA",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| emulate_get_version_ex_a(uc)),
                    )?;
                }
                LegacyWin64Import::GetSystemInfo => {
                    uc(
                        "write GetSystemInfo return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetSystemInfo import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_system_info(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetStartupInfoW => {
                    uc(
                        "write GetStartupInfoW return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetStartupInfoW import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_startup_info_w(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::RtlCaptureContext => {
                    uc(
                        "write RtlCaptureContext return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install RtlCaptureContext import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_rtl_capture_context(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetStdHandle => {
                    uc(
                        "write GetStdHandle return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetStdHandle import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_std_handle(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetConsoleMode => {
                    uc(
                        "write GetConsoleMode return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetConsoleMode import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_console_mode(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetFileType => {
                    uc("write GetFileType return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install GetFileType import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_file_type(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::WsPrintfA => {
                    uc("write wsprintfA return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install wsprintfA",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = guest_wsprintf_a(unicorn);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::CreateFileA
                | LegacyWin64Import::ReadFile
                | LegacyWin64Import::GetFileSizeEx
                | LegacyWin64Import::GetFileInformationByHandle
                | LegacyWin64Import::SetFilePointerEx => {
                    uc("write file API return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install file API",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            let result = if implementation == LegacyWin64Import::CreateFileA {
                                guest_create_file(unicorn, false)
                            } else {
                                guest_windows_file_io(unicorn, implementation)
                            };
                            finish_windows_file_api(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::CreateFileW => {
                    uc("write CreateFileW return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install bounded CreateFileW import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_create_file_w(unicorn);
                        }),
                    )?;
                }
                operation @ (LegacyWin64Import::FindFirstFileA
                | LegacyWin64Import::FindNextFileA
                | LegacyWin64Import::FindClose) => {
                    uc("write file search return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install file search",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_guest_file_search(unicorn, operation);
                        }),
                    )?;
                }
                LegacyWin64Import::FindFirstFileExW => {
                    uc(
                        "write FindFirstFileExW return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install bounded FindFirstFileExW import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_find_first_file_ex_w(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::Errno => {
                    uc("write _errno return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _errno",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = guest_errno_pointer(unicorn);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::GetHostByName => {
                    uc(
                        "write gethostbyname return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install gethostbyname",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = guest_gethostbyname(unicorn);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::GetAdaptersAddresses => {
                    uc(
                        "write GetAdaptersAddresses return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetAdaptersAddresses",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = guest_get_adapters_addresses(unicorn);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::GetAdaptersInfo => {
                    uc(
                        "write GetAdaptersInfo return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetAdaptersInfo",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = guest_get_adapters_info(unicorn);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::GetAddrInfo => {
                    uc("write getaddrinfo return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install getaddrinfo",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = guest_getaddrinfo_local(unicorn);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::FreeAddrInfo => {
                    uc(
                        "write freeaddrinfo return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install freeaddrinfo",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = guest_freeaddrinfo_local(unicorn);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::InetNtop => {
                    uc("write inet_ntop return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install inet_ntop",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let result = guest_inet_ntop(unicorn);
                            finish_guest_stdio(unicorn, result);
                        }),
                    )?;
                }
                LegacyWin64Import::ExitThread => {
                    uc(
                        "write ExitThread tail jump",
                        unicorn.mem_write(stub, &[0x41, 0xff, 0xe3]),
                    )?;
                    uc(
                        "install ExitThread",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            if let Err(error) = guest_exit_thread(unicorn) {
                                fail_windows_thread_callback(unicorn, error);
                            }
                        }),
                    )?;
                }
                LegacyWin64Import::CreateThread | LegacyWin64Import::CrtBeginThreadEx => {
                    uc(
                        "write CreateThread callback tail jump",
                        unicorn.mem_write(stub, &[0x41, 0xff, 0xe3]),
                    )?;
                    uc(
                        "install bounded CreateThread import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_create_thread(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::NtWriteFile => {
                    uc("write NtWriteFile return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install bounded NtWriteFile import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_nt_write_file(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::WakeByAddressAll => {
                    // WakeByAddressAll is a VOID function.  A plain RET preserves
                    // RAX while the hook updates only guest-owned waiter state.
                    uc(
                        "write WakeByAddressAll return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install bounded WakeByAddressAll import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_wake_by_address_all(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::WakeByAddressSingle => {
                    uc(
                        "write WakeByAddressSingle return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install bounded WakeByAddressSingle import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_wake_by_address(unicorn, false);
                        }),
                    )?;
                }
                LegacyWin64Import::WaitOnAddress => {
                    uc(
                        "write WaitOnAddress return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install cooperative WaitOnAddress import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_wait_on_address(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::CreateMutexA
                | LegacyWin64Import::ReleaseMutex
                | LegacyWin64Import::CreateSemaphoreA
                | LegacyWin64Import::ReleaseSemaphore
                | LegacyWin64Import::CreateEventA
                | LegacyWin64Import::CreateEventW
                | LegacyWin64Import::OpenEventA
                | LegacyWin64Import::OpenEventW
                | LegacyWin64Import::SetEvent
                | LegacyWin64Import::ResetEvent => {
                    uc("write mutex return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install mutex",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_windows_kernel_object(unicorn, implementation);
                        }),
                    )?;
                }
                LegacyWin64Import::WaitForSingleObject
                | LegacyWin64Import::WaitForSingleObjectEx
                | LegacyWin64Import::CloseHandle
                | LegacyWin64Import::SetThreadStackGuarantee => {
                    uc(
                        "write Windows thread lifecycle return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install Windows thread lifecycle import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_windows_thread_lifecycle(unicorn, implementation);
                        }),
                    )?;
                }
                LegacyWin64Import::GetProcessAffinityMask => {
                    uc(
                        "write process affinity return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install process affinity",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| {
                            emulate_get_process_affinity_mask(uc)
                        }),
                    )?;
                }
                LegacyWin64Import::GetCurrentProcess => {
                    // Win64 current-process pseudo handle is sign-extended -1.
                    uc(
                        "install current-process pseudo handle",
                        unicorn.mem_write(stub, &deterministic_u64_stub(u64::MAX)),
                    )?;
                }
                LegacyWin64Import::GetCurrentThread => {
                    uc(
                        "install current-thread pseudo handle",
                        unicorn.mem_write(stub, &deterministic_u64_stub(u64::MAX - 1)),
                    )?;
                }
                LegacyWin64Import::SwitchToThread => {
                    uc(
                        "write cooperative SwitchToThread return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install cooperative SwitchToThread",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_switch_to_thread(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::ResumeThread => {
                    uc(
                        "write ResumeThread callback tail jump",
                        unicorn.mem_write(stub, &[0x41, 0xff, 0xe3]),
                    )?;
                    uc(
                        "install bounded ResumeThread import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_resume_thread(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetCommandLineA => {
                    uc(
                        "write GetCommandLineA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetCommandLineA import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_command_line_a(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetCommandLineW => {
                    uc(
                        "write GetCommandLineW return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetCommandLineW import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_command_line_w(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetACP => {
                    uc(
                        "install deterministic GetACP import",
                        unicorn.mem_write(stub, &deterministic_i32_stub(932)),
                    )?;
                }
                LegacyWin64Import::GetSystemDefaultLCID => {
                    // Match the deterministic Japanese CP932 locale exposed by
                    // GetACP and admitted by the Unicode locale helpers.
                    uc(
                        "install deterministic GetSystemDefaultLCID import",
                        unicorn.mem_write(stub, &deterministic_i32_stub(0x0411)),
                    )?;
                }
                LegacyWin64Import::GetCPInfo => {
                    uc("write GetCPInfo return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install GetCPInfo import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_cp_info(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::IsProcessorFeaturePresent => {
                    uc(
                        "write IsProcessorFeaturePresent return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install IsProcessorFeaturePresent import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_is_processor_feature_present(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::IsDebuggerPresent => {
                    uc(
                        "install deterministic IsDebuggerPresent import",
                        unicorn.mem_write(stub, &deterministic_i32_stub(0)),
                    )?;
                }
                LegacyWin64Import::GetCurrentThreadId => {
                    uc(
                        "write GetCurrentThreadId return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install deterministic guest thread identity",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            let id = unicorn.get_data().current_windows_thread_id;
                            let _ = unicorn.reg_write(RegisterX86::RAX, u64::from(id));
                        }),
                    )?;
                }
                LegacyWin64Import::GetCurrentProcessId => {
                    uc(
                        "install deterministic Windows identity import",
                        unicorn.mem_write(stub, &deterministic_i32_stub(1)),
                    )?;
                }
                LegacyWin64Import::QueryPerformanceCounter => {
                    uc(
                        "write QueryPerformanceCounter return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install QueryPerformanceCounter import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_query_performance_counter(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::QueryPerformanceFrequency => {
                    uc(
                        "write QueryPerformanceFrequency return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install QueryPerformanceFrequency import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_query_performance_frequency(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetEnvironmentVariableA => {
                    uc(
                        "write deterministic guest environment value",
                        unicorn.mem_write(HOST_ENVIRONMENT_VALUE, b"1\0"),
                    )?;
                    uc(
                        "write GetEnvironmentVariableA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetEnvironmentVariableA import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_environment_variable_a(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetEnvironmentVariableW => {
                    uc(
                        "write GetEnvironmentVariableW return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetEnvironmentVariableW import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_environment_variable_w(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetEnvironmentStringsW => {
                    uc(
                        "write GetEnvironmentStringsW return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetEnvironmentStringsW import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_environment_strings_w(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::FreeEnvironmentStringsW => {
                    uc(
                        "write FreeEnvironmentStringsW return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install FreeEnvironmentStringsW import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_free_environment_strings_w(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::WideCharToMultiByte => {
                    uc(
                        "write WideCharToMultiByte return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install WideCharToMultiByte import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_wide_char_to_multi_byte(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::MultiByteToWideChar => {
                    uc(
                        "write MultiByteToWideChar return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install MultiByteToWideChar import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_multi_byte_to_wide_char(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetStringTypeW => {
                    uc(
                        "write GetStringTypeW return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetStringTypeW import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_string_type_w(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::LCMapStringW => {
                    uc(
                        "write LCMapStringW return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install LCMapStringW import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_lc_map_string_w(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetLastError
                | LegacyWin64Import::SetLastError
                | LegacyWin64Import::FormatMessageA => {
                    uc(
                        "write last-error import return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install last-error import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_windows_last_error(unicorn, implementation);
                        }),
                    )?;
                }
                LegacyWin64Import::SetThreadErrorMode => {
                    uc(
                        "write SetThreadErrorMode return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install SetThreadErrorMode import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_set_thread_error_mode(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::LoadLibraryExW => {
                    uc(
                        "write LoadLibraryExW return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install LoadLibraryExW import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_load_library_ex_w(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::LoadLibraryExA => {
                    uc(
                        "write LoadLibraryExA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install LoadLibraryExA",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_load_library_ex_a(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::LoadLibraryA => {
                    uc(
                        "write LoadLibraryA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install LoadLibraryA import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_load_library_a(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::FreeLibrary => {
                    uc("write FreeLibrary return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install FreeLibrary import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_free_library(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::FlsAlloc
                | LegacyWin64Import::FlsGetValue
                | LegacyWin64Import::FlsSetValue => {
                    uc("write FLS import return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install FLS import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_fls(unicorn, implementation);
                        }),
                    )?;
                }
                LegacyWin64Import::FlsFree => {
                    uc(
                        "write FlsFree callback tail jump",
                        unicorn.mem_write(stub, &[0x41, 0xff, 0xe3]),
                    )?;
                    uc(
                        "install FlsFree import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_fls_free(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::TlsAlloc
                | LegacyWin64Import::TlsGetValue
                | LegacyWin64Import::TlsSetValue
                | LegacyWin64Import::TlsFree => {
                    uc("write TLS import return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install TLS import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_tls(unicorn, implementation);
                        }),
                    )?;
                }
                LegacyWin64Import::ExplicitMsvcRuntimeZero => {
                    // This finite allowlist mirrors the prior deterministic-zero
                    // behavior for CRT startup/teardown only. Every other unknown
                    // import remains a typed trap.
                }
                LegacyWin64Import::CrtInitterm | LegacyWin64Import::CrtInittermE => {
                    uc(
                        "write CRT initializer tail jump",
                        unicorn.mem_write(stub, &[0x41, 0xff, 0xe3]),
                    )?;
                    let stop_on_error = implementation == LegacyWin64Import::CrtInittermE;
                    uc(
                        "install CRT initializer import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_crt_initterm(unicorn, stop_on_error);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtInitializeOnexitTable
                | LegacyWin64Import::CrtRegisterOnexitFunction => {
                    uc("write CRT onexit return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install CRT onexit import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_crt_onexit(unicorn, implementation);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtExecuteOnexitTable => {
                    uc(
                        "write CRT onexit tail jump",
                        unicorn.mem_write(stub, &[0x41, 0xff, 0xe3]),
                    )?;
                    uc(
                        "install CRT onexit execution import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_crt_onexit(unicorn, implementation);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtPutenv => {
                    uc("write putenv return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install putenv",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_putenv(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtPutenvS => {
                    uc("write _putenv_s return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _putenv_s",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_putenv_s(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtWgetenv => {
                    uc(
                        "write CRT _wgetenv return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install CRT _wgetenv import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_wgetenv(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtWenviron => {
                    uc(
                        "write CRT __p__wenviron return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install CRT __p__wenviron",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_wenviron(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtGetenv => {
                    uc(
                        "write deterministic guest environment value",
                        unicorn.mem_write(HOST_ENVIRONMENT_VALUE, b"1\0"),
                    )?;
                    uc(
                        "write deterministic getenv return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install deterministic getenv import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_getenv(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtSetTerminate => {
                    uc(
                        "write CRT set_terminate return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install CRT set_terminate import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_set_terminate(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::InitializeCriticalSection
                | LegacyWin64Import::InitializeCriticalSectionAndSpinCount
                | LegacyWin64Import::InitializeCriticalSectionEx
                | LegacyWin64Import::EnterCriticalSection
                | LegacyWin64Import::LeaveCriticalSection
                | LegacyWin64Import::DeleteCriticalSection => {
                    uc(
                        "write critical-section return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install critical-section import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_windows_critical_section(unicorn, implementation);
                        }),
                    )?;
                }
                LegacyWin64Import::SetSecurityDescriptorDacl => {
                    uc(
                        "write descriptor DACL setter return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install descriptor DACL setter",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_set_security_descriptor_dacl(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::InitializeSecurityDescriptor => {
                    uc(
                        "write security descriptor initializer return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install security descriptor initializer",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_initialize_security_descriptor(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::InitializeSrwLock
                | LegacyWin64Import::AcquireSrwLockExclusive
                | LegacyWin64Import::TryAcquireSrwLockExclusive
                | LegacyWin64Import::ReleaseSrwLockExclusive => {
                    uc("write SRW return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install SRW import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_windows_srw_lock(unicorn, implementation);
                        }),
                    )?;
                }
                operation @ (LegacyWin64Import::InitializeConditionVariable
                | LegacyWin64Import::SleepConditionVariableSrw
                | LegacyWin64Import::WakeConditionVariable
                | LegacyWin64Import::WakeAllConditionVariable) => {
                    uc(
                        "write condition variable return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install condition variable import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_windows_condition_variable_srw(unicorn, operation);
                        }),
                    )?;
                }
                LegacyWin64Import::ExpandEnvironmentStringsA => {
                    uc(
                        "write ExpandEnvironmentStringsA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install ExpandEnvironmentStringsA",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| {
                            emulate_expand_environment_strings_a(uc)
                        }),
                    )?;
                }
                LegacyWin64Import::GetModuleHandleA => {
                    uc(
                        "write GetModuleHandleA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetModuleHandleA",
                        unicorn
                            .add_code_hook(stub, stub, |uc, _, _| emulate_get_module_handle_a(uc)),
                    )?;
                }
                LegacyWin64Import::GetModuleHandleW => {
                    uc(
                        "write GetModuleHandleW return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetModuleHandleW import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_module_handle_w(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetModuleHandleExA => {
                    uc(
                        "write GetModuleHandleExA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetModuleHandleExA import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_module_handle_ex_a(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetModuleHandleExW => {
                    uc(
                        "write GetModuleHandleExW return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetModuleHandleExW import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_module_handle_ex_w(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetModuleFileNameW => {
                    uc(
                        "write GetModuleFileNameW return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetModuleFileNameW import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_module_file_name_w(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::LoadLibraryW => {
                    uc(
                        "write LoadLibraryW return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install LoadLibraryW import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_load_library_w(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetProcAddress => {
                    uc(
                        "write GetProcAddress return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install GetProcAddress import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_proc_address(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::InitializeSListHead => {
                    uc(
                        "write InitializeSListHead return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install InitializeSListHead import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_initialize_slist_head(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::DisableThreadLibraryCalls => {
                    uc(
                        "install deterministic DisableThreadLibraryCalls import",
                        unicorn.mem_write(stub, &deterministic_i32_stub(1)),
                    )?;
                }
                LegacyWin64Import::ProcessPrng => {
                    uc("write ProcessPrng return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install ProcessPrng import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_process_prng(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::GetProcessHeap => {
                    uc(
                        "install deterministic GetProcessHeap import",
                        unicorn.mem_write(stub, &deterministic_u64_stub(PROCESS_HEAP_HANDLE)),
                    )?;
                }
                LegacyWin64Import::OutputDebugStringA => {
                    uc(
                        "write OutputDebugStringA return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install OutputDebugStringA import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_output_debug_string_a(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtLocaleNames => {
                    uc(
                        "write CRT locale names return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install CRT locale names",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_locale_names(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtLocaleConv => {
                    uc("write localeconv return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install localeconv",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_localeconv(unicorn);
                        }),
                    )?;
                }
                operation @ (LegacyWin64Import::CrtCreateLocale
                | LegacyWin64Import::CrtFreeLocale) => {
                    uc(
                        "write CRT locale object return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install CRT locale object API",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_crt_locale_object(unicorn, operation);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtPctype => {
                    uc(
                        "write __pctype_func return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install __pctype_func",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_pctype(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtMbCurMax => {
                    // The supported C locale has single-byte characters.
                    // Non-C locale mutations remain explicit failures.
                    uc(
                        "install C locale MB_CUR_MAX query",
                        unicorn.mem_write(stub, &deterministic_u64_stub(1)),
                    )?;
                }
                LegacyWin64Import::CrtLocaleCodePage
                | LegacyWin64Import::CrtLocaleCollateCodePage => {
                    uc(
                        "install CRT locale codepage query",
                        unicorn.mem_write(stub, &deterministic_u64_stub(0)),
                    )?;
                }
                LegacyWin64Import::CrtSetLocale(wide) => {
                    uc("write _wsetlocale return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _wsetlocale",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_crt_setlocale(unicorn, wide);
                        }),
                    )?;
                }
                operation @ (LegacyWin64Import::CrtLocaleLock
                | LegacyWin64Import::CrtLocaleUnlock) => {
                    let release = operation == LegacyWin64Import::CrtLocaleUnlock;
                    uc(
                        "write CRT locale lock return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install CRT locale lock",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_crt_locale_lock(unicorn, release);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtTimeNames(months) => {
                    uc(
                        "write CRT time names return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install CRT time names",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_crt_time_names(unicorn, months);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtWideTimeNames(months) => {
                    uc(
                        "write wide CRT time names return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install wide CRT time names",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_crt_wide_time_names(unicorn, months);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtTimeLocaleNames => {
                    uc(
                        "write CRT time locale return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install CRT time locale",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_time_locale_names(unicorn);
                        }),
                    )?;
                }
                operation @ (LegacyWin64Import::EncodePointer
                | LegacyWin64Import::DecodePointer) => {
                    let decode = operation == LegacyWin64Import::DecodePointer;
                    uc(
                        "write pointer encoding return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install pointer encoding",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_windows_pointer_encoding(unicorn, decode);
                        }),
                    )?;
                }
                LegacyWin64Import::StreamBufferPointers => {
                    uc(
                        "write stream buffer pointers return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install stream buffer pointers",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_get_stream_buffer_pointers(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::AcRtIobFunc => {
                    uc(
                        "write standard FILE return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install standard FILE import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_acrt_iob_func(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::Fgetc
                | LegacyWin64Import::Ungetc
                | LegacyWin64Import::Fgets
                | LegacyWin64Import::Fread
                | LegacyWin64Import::Feof
                | LegacyWin64Import::Ferror
                | LegacyWin64Import::LockFile
                | LegacyWin64Import::UnlockFile
                | LegacyWin64Import::Fflush
                | LegacyWin64Import::Fwrite
                | LegacyWin64Import::Fclose => {
                    uc("write stdio return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install stdio",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_guest_stdio(unicorn, implementation);
                        }),
                    )?;
                }
                operation @ (LegacyWin64Import::Fseeki64
                | LegacyWin64Import::Ftelli64
                | LegacyWin64Import::Fsetpos
                | LegacyWin64Import::Fgetpos
                | LegacyWin64Import::Rewind) => {
                    uc(
                        "write CRT stream position return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install CRT stream position",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_crt_stream_position(unicorn, operation);
                        }),
                    )?;
                }
                operation @ (LegacyWin64Import::CrtOpen(_)
                | LegacyWin64Import::CrtRead
                | LegacyWin64Import::CrtClose
                | LegacyWin64Import::CrtLseek64
                | LegacyWin64Import::CrtSetMode) => {
                    uc(
                        "write CRT descriptor return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install CRT descriptor import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_crt_descriptor(unicorn, operation);
                        }),
                    )?;
                }
                LegacyWin64Import::Strerror => {
                    uc("write strerror return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strerror",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_crt_strerror(unicorn)
                        }),
                    )?;
                }
                LegacyWin64Import::Wfopen => {
                    uc("write _wfopen return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _wfopen",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| emulate_wfopen(unicorn)),
                    )?;
                }
                LegacyWin64Import::Wfsopen => {
                    uc("write _wfsopen return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _wfsopen",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| emulate_wfsopen(unicorn)),
                    )?;
                }
                LegacyWin64Import::Fopen => {
                    uc("write fopen return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install fopen",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_fopen(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::Fsopen => {
                    uc("write _fsopen return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _fsopen",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| emulate_fsopen(unicorn)),
                    )?;
                }
                LegacyWin64Import::FopenS => {
                    uc("write fopen_s return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install fopen_s import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_fopen_s(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::CrtSrand | LegacyWin64Import::CrtRand => {
                    uc("write CRT random return", unicorn.mem_write(stub, &[0xc3]))?;
                    let seed = matches!(implementation, LegacyWin64Import::CrtSrand);
                    uc(
                        "install CRT random",
                        unicorn.add_code_hook(stub, stub, move |uc, _, _| {
                            let result = (|| -> Result<u64, String> {
                                let input = if seed {
                                    Some(read_win64_import_argument(uc, 0)? as u32)
                                } else {
                                    None
                                };
                                let thread = uc.get_data().current_windows_thread_id;
                                let state = uc
                                    .get_data_mut()
                                    .crt_random_states
                                    .entry(thread)
                                    .or_insert(1);
                                if let Some(input) = input {
                                    *state = input;
                                    Ok(0)
                                } else {
                                    *state = state.wrapping_mul(214013).wrapping_add(2531011);
                                    Ok(u64::from((*state >> 16) & 0x7fff))
                                }
                            })();
                            finish_guest_stdio(uc, result);
                        }),
                    )?;
                }
                LegacyWin64Import::MbsuprS => {
                    uc("write _mbsupr_s return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _mbsupr_s",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| emulate_mbsupr_s(uc)),
                    )?;
                }
                LegacyWin64Import::DupenvS => {
                    uc("write _dupenv_s return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install _dupenv_s",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| emulate_dupenv_s(uc)),
                    )?;
                }
                LegacyWin64Import::StrcatS => {
                    uc("write strcat_s return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strcat_s",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| emulate_strcat_s(uc)),
                    )?;
                }
                LegacyWin64Import::StrcpyS => {
                    uc("write strcpy_s return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strcpy_s import",
                        unicorn.add_code_hook(stub, stub, |uc, _, _| {
                            emulate_secure_string_copy(uc, false);
                        }),
                    )?;
                }
                LegacyWin64Import::StrncpyS => {
                    uc("write strncpy_s return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install strncpy_s import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_strncpy_s(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::HeapAlloc
                | LegacyWin64Import::HeapFree
                | LegacyWin64Import::HeapReAlloc => {
                    uc(
                        "write process heap return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install process heap import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_process_heap(unicorn, implementation);
                        }),
                    )?;
                }
                LegacyWin64Import::HeapCreate | LegacyWin64Import::HeapDestroy => {
                    uc(
                        "write private heap return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install private heap import",
                        unicorn.add_code_hook(stub, stub, move |unicorn, _, _| {
                            emulate_private_heap_lifecycle(unicorn, implementation);
                        }),
                    )?;
                }
                LegacyWin64Import::WsaStartup => {
                    uc("write WSAStartup return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install WSAStartup import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_wsa_startup(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::WsaCleanup => {
                    uc("write WSACleanup return", unicorn.mem_write(stub, &[0xc3]))?;
                    uc(
                        "install WSACleanup import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_wsa_cleanup(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::RtlPcToFileHeader => {
                    uc(
                        "write RtlPcToFileHeader return",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install RtlPcToFileHeader import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_rtl_pc_to_file_header(unicorn);
                        }),
                    )?;
                }
                LegacyWin64Import::RaiseException => {
                    uc(
                        "write RaiseException trap",
                        unicorn.mem_write(stub, &[0xc3]),
                    )?;
                    uc(
                        "install RaiseException import",
                        unicorn.add_code_hook(stub, stub, |unicorn, _, _| {
                            emulate_raise_exception(unicorn);
                        }),
                    )?;
                }
            }
        }
        Win64ImportDispatch::OpenClBridge(symbol) => {
            install_opencl_import_bridge(unicorn, stub, symbol)?;
        }
        Win64ImportDispatch::UnsupportedGpuLibrary(_)
        | Win64ImportDispatch::UnsupportedLegacyImport => {
            install_unsupported_import_trap(
                unicorn,
                stub,
                normalize_import_library_name(library),
                symbol.to_string(),
            )?;
        }
        Win64ImportDispatch::UnsupportedVcomp => {
            return Err(GuestError::Callback(format!(
                "unsupported VCOMP import: {symbol}"
            )));
        }
    }
    Ok(dispatch)
}
