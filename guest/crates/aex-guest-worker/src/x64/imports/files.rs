//! Console handles, guest file imports, and CRT file-mode validation.

use super::crt::set_guest_crt_errno;
use super::helpers::{guest_range_has_permission, read_win64_import_argument};
use crate::x64::callbacks::read_crt_stdio_c_string;
use crate::x64::files::{finish_guest_stdio, open_guest_stream};
use crate::x64::types::GuestState;
use crate::x64::windows_files::{finish_windows_file_api, guest_create_file};
use crate::x64::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_FILENAME_EXCED_RANGE, ERROR_INVALID_HANDLE,
    ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, ERROR_PATH_NOT_FOUND, MAX_CRT_STRING_BYTES, Prot,
    RegisterX86, Unicorn, WINDOWS_STANDARD_ERROR_TOKEN, WINDOWS_STANDARD_INPUT_TOKEN,
    WINDOWS_STANDARD_OUTPUT_TOKEN,
};

pub(in crate::x64) fn emulate_get_std_handle(unicorn: &mut Unicorn<'_, GuestState>) {
    const STD_INPUT_HANDLE: u32 = (-10i32) as u32;
    const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
    const STD_ERROR_HANDLE: u32 = (-12i32) as u32;
    const INVALID_HANDLE_VALUE: u64 = u64::MAX;
    let selector = read_win64_import_argument(unicorn, 0).unwrap_or_default() as u32;
    let returned = match selector {
        STD_INPUT_HANDLE => WINDOWS_STANDARD_INPUT_TOKEN,
        STD_OUTPUT_HANDLE => WINDOWS_STANDARD_OUTPUT_TOKEN,
        STD_ERROR_HANDLE => WINDOWS_STANDARD_ERROR_TOKEN,
        _ => {
            unicorn.get_data_mut().windows_last_error = ERROR_INVALID_HANDLE;
            INVALID_HANDLE_VALUE
        }
    };
    let _ = unicorn.reg_write(RegisterX86::RAX, returned);
}

pub(in crate::x64) fn emulate_get_console_mode(unicorn: &mut Unicorn<'_, GuestState>) {
    let _handle = read_win64_import_argument(unicorn, 0).unwrap_or_default();
    let _mode_output = read_win64_import_argument(unicorn, 1).unwrap_or_default();
    // The synthetic standard streams intentionally model redirected endpoints,
    // not host console buffers. Windows reports ERROR_INVALID_HANDLE when
    // GetConsoleMode is used on a redirected pipe/file handle and leaves the
    // caller's mode storage untouched.
    unicorn.get_data_mut().windows_last_error = ERROR_INVALID_HANDLE;
    let _ = unicorn.reg_write(RegisterX86::RAX, 0);
}

pub(in crate::x64) fn emulate_get_file_type(unicorn: &mut Unicorn<'_, GuestState>) {
    const FILE_TYPE_UNKNOWN: u64 = 0;
    const FILE_TYPE_CHAR: u64 = 2;
    const FILE_TYPE_PIPE: u64 = 3;
    let handle = read_win64_import_argument(unicorn, 0).unwrap_or_default();
    let returned = if let Some(file) = unicorn.get_data().guest_files.windows_files.get(&handle) {
        if file.null_device { FILE_TYPE_CHAR } else { 1 }
    } else if matches!(
        handle,
        WINDOWS_STANDARD_INPUT_TOKEN | WINDOWS_STANDARD_OUTPUT_TOKEN | WINDOWS_STANDARD_ERROR_TOKEN
    ) {
        FILE_TYPE_PIPE
    } else {
        unicorn.get_data_mut().windows_last_error = ERROR_INVALID_HANDLE;
        FILE_TYPE_UNKNOWN
    };
    let _ = unicorn.reg_write(RegisterX86::RAX, returned);
}

pub(super) fn emulate_fopen_s(unicorn: &mut Unicorn<'_, GuestState>) {
    const EINVAL: u32 = 22;

    let result = (|| -> Result<u32, String> {
        let result_pointer = read_win64_import_argument(unicorn, 0)?;
        let filename_pointer = read_win64_import_argument(unicorn, 1)?;
        let mode_pointer = read_win64_import_argument(unicorn, 2)?;

        if result_pointer == 0 {
            return Ok(EINVAL);
        }
        if !guest_range_has_permission(unicorn, result_pointer, 8, Prot::WRITE)? {
            return Err(format!(
                "fopen_s result pointer {result_pointer:#x} is not writable"
            ));
        }

        // UCRT's invalid-parameter path preserves a non-null result slot when
        // either string pointer is NULL. Return errno_t and update the calling
        // thread's errno through the same storage used by the _errno pointer.
        if filename_pointer == 0 || mode_pointer == 0 {
            return Ok(EINVAL);
        }
        let filename = read_crt_stdio_c_string(
            unicorn,
            filename_pointer,
            MAX_CRT_STRING_BYTES,
            "fopen_s filename",
        )?;
        const MAX_FOPEN_MODE_BYTES: u64 = 64;
        let mode =
            read_crt_stdio_c_string(unicorn, mode_pointer, MAX_FOPEN_MODE_BYTES, "fopen_s mode")?;
        let (stream, errno) = open_guest_stream(unicorn, &filename, &mode)?;
        unicorn
            .mem_write(result_pointer, &stream.to_le_bytes())
            .map_err(|error| format!("fopen_s result write failed: {error}"))?;
        Ok(errno)
    })();

    match result {
        Ok(errno) => {
            if let Err(error) = set_guest_crt_errno(unicorn, errno) {
                finish_guest_stdio(unicorn, Err(error));
                return;
            }
            let _ = unicorn.reg_write(RegisterX86::RAX, u64::from(errno));
        }
        Err(error) => {
            if unicorn.get_data().callback_error.is_none() {
                unicorn.get_data_mut().callback_error = Some(error);
            }
            let _ = unicorn.emu_stop();
        }
    }
}

pub(in crate::x64) fn trim_leading_crt_mode_spaces(mut value: &[u8]) -> &[u8] {
    while let Some(rest) = value.strip_prefix(b" ") {
        value = rest;
    }
    value
}

pub(in crate::x64) fn valid_fopen_mode(mode: &[u8]) -> bool {
    let mode = trim_leading_crt_mode_spaces(mode);
    let Some((&first, suffix)) = mode.split_first() else {
        return false;
    };
    if !matches!(first, b'r' | b'w' | b'a') {
        return false;
    }

    let mut seen_plus = false;
    let mut seen_text_mode = false;
    let mut seen_commit_mode = false;
    let mut seen_scan_mode = false;
    let mut seen_temporary = false;
    let mut seen_delete = false;
    let mut parse_flag = |byte: u8| -> bool {
        match byte {
            b' ' => true,
            b'+' if !seen_plus => {
                seen_plus = true;
                true
            }
            b'b' | b't' if !seen_text_mode => {
                seen_text_mode = true;
                true
            }
            b'c' | b'n' if !seen_commit_mode => {
                seen_commit_mode = true;
                true
            }
            b'S' | b'R' if !seen_scan_mode => {
                seen_scan_mode = true;
                true
            }
            b'T' if !seen_temporary => {
                seen_temporary = true;
                true
            }
            b'D' if !seen_delete => {
                seen_delete = true;
                true
            }
            b'N' => true,
            b'x' if first == b'w' => true,
            _ => false,
        }
    };

    let (core_flags, comma_options) = match suffix.iter().position(|byte| *byte == b',') {
        Some(comma) => (&suffix[..comma], Some(&suffix[comma + 1..])),
        None => (suffix, None),
    };
    if !core_flags.iter().copied().all(&mut parse_flag) {
        return false;
    }

    let Some(mut options) = comma_options else {
        return true;
    };
    options = trim_leading_crt_mode_spaces(options);
    if options.is_empty() {
        return false;
    }

    let Some(mut encoding) = options.strip_prefix(b"ccs") else {
        return false;
    };
    encoding = trim_leading_crt_mode_spaces(encoding);
    let Some(rest) = encoding.strip_prefix(b"=") else {
        return false;
    };
    encoding = trim_leading_crt_mode_spaces(rest);
    let encoding_length = [b"UTF-16LE".as_slice(), b"UNICODE", b"UTF-8"]
        .into_iter()
        .find(|candidate| {
            encoding.len() >= candidate.len()
                && encoding[..candidate.len()].eq_ignore_ascii_case(candidate)
        })
        .map(<[u8]>::len);
    let Some(encoding_length) = encoding_length else {
        return false;
    };
    encoding[encoding_length..].iter().all(|byte| *byte == b' ')
}

pub(super) fn emulate_nt_write_file(unicorn: &mut Unicorn<'_, GuestState>) {
    const STATUS_SUCCESS: u32 = 0x0000_0000;
    const STATUS_ACCESS_VIOLATION: u32 = 0xc000_0005;
    const STATUS_INVALID_HANDLE: u32 = 0xc000_0008;
    const STATUS_INVALID_PARAMETER: u32 = 0xc000_000d;
    const IO_STATUS_BLOCK_SIZE: u64 = 16;
    const MAX_DIAGNOSTIC_WRITE_BYTES: u32 = 1024 * 1024;

    let result = (|| -> Result<u32, String> {
        let file_handle = read_win64_import_argument(unicorn, 0)?;
        let event = read_win64_import_argument(unicorn, 1)?;
        let apc_routine = read_win64_import_argument(unicorn, 2)?;
        let apc_context = read_win64_import_argument(unicorn, 3)?;
        let io_status_block = read_win64_import_argument(unicorn, 4)?;
        let buffer = read_win64_import_argument(unicorn, 5)?;
        // Length is an ULONG.  The upper half of its Win64 argument register or
        // stack slot is unspecified and is non-zero in the observed Rust AEXes.
        let length = read_win64_import_argument(unicorn, 6)? as u32;
        let byte_offset = read_win64_import_argument(unicorn, 7)?;
        let key = read_win64_import_argument(unicorn, 8)?;

        if !matches!(
            file_handle,
            WINDOWS_STANDARD_OUTPUT_TOKEN | WINDOWS_STANDARD_ERROR_TOKEN
        ) {
            return Ok(STATUS_INVALID_HANDLE);
        }
        // The synthetic streams are synchronous diagnostic sinks.  They have
        // no host object capable of signaling events or dispatching APCs, and
        // do not model seekable offsets or keyed file operations.
        if event != 0
            || apc_routine != 0
            || apc_context != 0
            || byte_offset != 0
            || key != 0
            || length > MAX_DIAGNOSTIC_WRITE_BYTES
        {
            return Ok(STATUS_INVALID_PARAMETER);
        }
        if io_status_block == 0
            || !guest_range_has_permission(
                unicorn,
                io_status_block,
                IO_STATUS_BLOCK_SIZE,
                Prot::WRITE,
            )?
        {
            return Ok(STATUS_ACCESS_VIOLATION);
        }
        if length != 0
            && (buffer == 0
                || !guest_range_has_permission(unicorn, buffer, u64::from(length), Prot::READ)?)
        {
            return Ok(STATUS_ACCESS_VIOLATION);
        }

        // Read only after every pointer and policy check has passed.  This is
        // bounded above and intentionally discarded: guest diagnostics must
        // never reach host descriptors, terminals, or files.
        if length != 0 {
            unicorn
                .mem_read_as_vec(buffer, length as usize)
                .map_err(|error| format!("NtWriteFile payload read failed: {error}"))?;
        }
        let mut io_status = [0u8; IO_STATUS_BLOCK_SIZE as usize];
        io_status[..4].copy_from_slice(&STATUS_SUCCESS.to_le_bytes());
        io_status[8..].copy_from_slice(&u64::from(length).to_le_bytes());
        unicorn
            .mem_write(io_status_block, &io_status)
            .map_err(|error| format!("NtWriteFile IO_STATUS_BLOCK write failed: {error}"))?;
        Ok(STATUS_SUCCESS)
    })();

    let status = match result {
        Ok(status) => status,
        Err(error) => {
            if unicorn.get_data().callback_error.is_none() {
                unicorn.get_data_mut().callback_error = Some(error);
            }
            STATUS_ACCESS_VIOLATION
        }
    };
    let _ = unicorn.reg_write(RegisterX86::RAX, u64::from(status));
}

pub(in crate::x64) fn emulate_create_file_w(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = guest_create_file(unicorn, true);
    finish_windows_file_api(unicorn, result);
}

pub(in crate::x64) fn emulate_find_first_file_ex_w(unicorn: &mut Unicorn<'_, GuestState>) {
    const INVALID_HANDLE_VALUE: u64 = u64::MAX;
    const MAX_PATH_UNITS: usize = 32_767;
    const WIN32_FIND_DATA_W_SIZE: u64 = 592;
    const FIND_EX_INFO_BASIC: u32 = 1;
    const FIND_EX_SEARCH_LIMIT_TO_DIRECTORIES: u32 = 1;
    const FIND_EX_SEARCH_LIMIT_TO_DEVICES: u32 = 2;
    const SUPPORTED_ADDITIONAL_FLAGS: u32 = 0x1 | 0x2 | 0x4;

    let fail = |unicorn: &mut Unicorn<'_, GuestState>, error: u32| {
        unicorn.get_data_mut().windows_last_error = error;
        let _ = unicorn.reg_write(RegisterX86::RAX, INVALID_HANDLE_VALUE);
    };
    let result = (|| {
        let path_pointer = read_win64_import_argument(unicorn, 0)?;
        if path_pointer == 0 {
            fail(unicorn, ERROR_PATH_NOT_FOUND);
            return Ok(());
        }
        let mut units = Vec::new();
        for index in 0..=MAX_PATH_UNITS {
            let address = path_pointer
                .checked_add((index as u64) * 2)
                .ok_or_else(|| "FindFirstFileExW path range overflows".to_string())?;
            let bytes = unicorn.mem_read_as_vec(address, 2).map_err(|error| {
                format!("FindFirstFileExW path {path_pointer:#x} is not fully readable: {error}")
            })?;
            let unit = u16::from_le_bytes([bytes[0], bytes[1]]);
            if unit == 0 {
                break;
            }
            if index == MAX_PATH_UNITS {
                fail(unicorn, ERROR_FILENAME_EXCED_RANGE);
                return Ok(());
            }
            units.push(unit);
        }
        if char::decode_utf16(units.iter().copied()).any(|character| character.is_err()) {
            fail(unicorn, ERROR_INVALID_PARAMETER);
            return Ok(());
        }
        if units.is_empty() {
            fail(unicorn, ERROR_PATH_NOT_FOUND);
            return Ok(());
        }

        let info_level = read_win64_import_argument(unicorn, 1)? as u32;
        let output = read_win64_import_argument(unicorn, 2)?;
        let search_op = read_win64_import_argument(unicorn, 3)? as u32;
        let search_filter = read_win64_import_argument(unicorn, 4)?;
        let additional_flags = read_win64_import_argument(unicorn, 5)? as u32;
        if info_level > FIND_EX_INFO_BASIC
            || search_op > FIND_EX_SEARCH_LIMIT_TO_DEVICES
            || search_filter != 0
            || additional_flags & !SUPPORTED_ADDITIONAL_FLAGS != 0
            || output == 0
            || !guest_range_has_permission(unicorn, output, WIN32_FIND_DATA_W_SIZE, Prot::WRITE)?
        {
            fail(unicorn, ERROR_INVALID_PARAMETER);
            return Ok(());
        }
        if search_op > FIND_EX_SEARCH_LIMIT_TO_DIRECTORIES {
            fail(unicorn, ERROR_NOT_SUPPORTED);
            return Ok(());
        }

        let path = String::from_utf16(&units)
            .map_err(|_| "FindFirstFileExW path contains malformed UTF-16".to_string())?;
        let normalized = path.replace('/', "\\");
        let components = normalized.split('\\').collect::<Vec<_>>();
        if normalized.starts_with("\\\\")
            || normalized.starts_with("\\?\\")
            || normalized.starts_with("\\.\\")
            || components.iter().any(|component| *component == "..")
        {
            fail(unicorn, ERROR_ACCESS_DENIED);
            return Ok(());
        }

        // The sealed guest namespace contains no mounted directory entries.
        // Do not translate the guest path or consult the host filesystem, and
        // leave WIN32_FIND_DATAW untouched when no match exists.
        fail(unicorn, ERROR_FILE_NOT_FOUND);
        Ok(())
    })();
    if let Err(error) = result {
        if unicorn.get_data().callback_error.is_none() {
            unicorn.get_data_mut().callback_error = Some(error);
        }
        let _ = unicorn.reg_write(RegisterX86::RAX, INVALID_HANDLE_VALUE);
        let _ = unicorn.emu_stop();
    }
}
