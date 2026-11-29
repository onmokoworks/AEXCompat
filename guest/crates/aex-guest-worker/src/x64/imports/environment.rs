//! Guest environment lookup, expansion, and owned environment blocks.

use super::crt::set_guest_crt_errno;
use super::helpers::{guest_range_has_permission, read_win64_import_argument};
use crate::x64::callbacks::{allocate_crt_region, free_crt_region, read_bounded_crt_c_string};
use crate::x64::environment::{
    GUEST_ENVIRONMENT_BORROWED_BYTES, guest_environment_block_w, guest_environment_value,
    guest_getenv_buffer,
};
use crate::x64::files::finish_guest_stdio;
use crate::x64::types::GuestState;
use crate::x64::{
    AtomicOrdering, ENVIRONMENT_STRINGS_BASE, ENVIRONMENT_STRINGS_END,
    ENVIRONMENT_STRINGS_NAMESPACE_SIZE, ERROR_ENVVAR_NOT_FOUND, ERROR_INVALID_PARAMETER,
    MAX_CRT_STRING_BYTES, MAX_WINDOWS_ENVIRONMENT_NAME_BYTES, NEXT_ENVIRONMENT_STRINGS_NAMESPACE,
    Prot, RegisterX86, Unicorn,
};

pub(super) fn emulate_crt_getenv(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<(), String> {
        let pointer = read_win64_import_argument(unicorn, 0)?;
        let name = read_windows_environment_name(unicorn, pointer, "CRT getenv")?;
        let returned = if let Some(value) = guest_environment_value(unicorn.get_data(), &name) {
            let mut terminated = Vec::with_capacity(value.len() + 1);
            terminated.extend_from_slice(&value);
            terminated.push(0);
            let buffer = guest_getenv_buffer(unicorn)?;
            unicorn
                .mem_write(buffer, &terminated)
                .map_err(|error| format!("CRT getenv value write failed: {error}"))?;
            buffer
        } else {
            0
        };
        unicorn
            .reg_write(RegisterX86::RAX, returned)
            .map_err(|error| format!("CRT getenv return write failed: {error}"))
    })();
    if let Err(error) = result {
        if unicorn.get_data().callback_error.is_none() {
            unicorn.get_data_mut().callback_error = Some(error);
        }
        let _ = unicorn.emu_stop();
    }
}

fn read_windows_environment_name(
    unicorn: &mut Unicorn<'_, GuestState>,
    pointer: u64,
    function: &str,
) -> Result<Vec<u8>, String> {
    if pointer == 0 {
        return Err(format!("{function} name pointer is null"));
    }
    let mut name = Vec::new();
    for index in 0..=MAX_WINDOWS_ENVIRONMENT_NAME_BYTES {
        let address = pointer
            .checked_add(index as u64)
            .ok_or_else(|| format!("{function} name address overflow"))?;
        let byte = unicorn
            .mem_read_as_vec(address, 1)
            .map_err(|error| format!("{function} name read failed: {error}"))?[0];
        if byte == 0 {
            return Ok(name);
        }
        if index == MAX_WINDOWS_ENVIRONMENT_NAME_BYTES {
            break;
        }
        name.push(byte);
    }
    Err(format!(
        "{function} name exceeds {MAX_WINDOWS_ENVIRONMENT_NAME_BYTES} bytes"
    ))
}

pub(in crate::x64) fn deterministic_guest_environment_value(name: &[u8]) -> Option<&'static [u8]> {
    deterministic_guest_environment_entries()
        .iter()
        .find_map(|(candidate, value)| name.eq_ignore_ascii_case(candidate).then_some(*value))
}

pub(in crate::x64) fn deterministic_guest_environment_entries()
-> &'static [(&'static [u8], &'static [u8])] {
    // Keep this sorted case-insensitively, matching the ordering of a Windows
    // environment block and the allowlist used by GetEnvironmentVariableA/W.
    &[
        (b"OPENCV_FOR_THREADS_NUM", b"1"),
        (b"OPENIMAGEIO_THREADS", b"1"),
    ]
}

pub(in crate::x64) fn environment_strings_range(
    state: &mut GuestState,
) -> Result<(u64, u64), String> {
    if state.environment_strings_base == 0 {
        let namespace = NEXT_ENVIRONMENT_STRINGS_NAMESPACE
            .fetch_update(AtomicOrdering::Relaxed, AtomicOrdering::Relaxed, |value| {
                value.checked_add(1)
            })
            .map_err(|_| "GetEnvironmentStringsW namespace exhausted".to_string())?;
        let offset = namespace
            .checked_mul(ENVIRONMENT_STRINGS_NAMESPACE_SIZE)
            .ok_or_else(|| "GetEnvironmentStringsW namespace exhausted".to_string())?;
        state.environment_strings_base = ENVIRONMENT_STRINGS_BASE
            .checked_add(offset)
            .ok_or_else(|| "GetEnvironmentStringsW namespace exhausted".to_string())?;
    }
    let end = state
        .environment_strings_base
        .checked_add(ENVIRONMENT_STRINGS_NAMESPACE_SIZE)
        .filter(|end| *end <= ENVIRONMENT_STRINGS_END)
        .ok_or_else(|| "GetEnvironmentStringsW namespace exhausted".to_string())?;
    Ok((
        state.environment_strings_base,
        end - GUEST_ENVIRONMENT_BORROWED_BYTES,
    ))
}

pub(super) fn emulate_get_environment_strings_w(unicorn: &mut Unicorn<'_, GuestState>) {
    const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
    let result = (|| -> Result<u64, String> {
        let block = guest_environment_block_w(unicorn.get_data());
        let allocation = unicorn
            .get_data()
            .crt_heap
            .prepare_environment_strings_allocation(block.len() as u64)
            .map_err(|error| error.to_string())?;
        let (range_start, range_end) = environment_strings_range(unicorn.get_data_mut())?;
        let pointer = unicorn
            .get_data()
            .crt_heap
            .first_fit(range_start, range_end, allocation)
            .map_err(|error| error.to_string())?;
        unicorn
            .mem_map(pointer, allocation.backing_size, Prot::READ | Prot::WRITE)
            .map_err(|error| format!("GetEnvironmentStringsW map failed: {error}"))?;
        if let Err(error) = unicorn.mem_write(pointer, &block) {
            let _ = unicorn.mem_unmap(pointer, allocation.backing_size);
            return Err(format!(
                "GetEnvironmentStringsW block write failed: {error}"
            ));
        }
        if let Err(error) = unicorn.get_data_mut().crt_heap.insert(pointer, allocation) {
            let _ = unicorn.mem_unmap(pointer, allocation.backing_size);
            return Err(error.to_string());
        }
        Ok(pointer)
    })();
    match result {
        Ok(pointer) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, pointer);
        }
        Err(_) => {
            unicorn.get_data_mut().windows_last_error = ERROR_NOT_ENOUGH_MEMORY;
            let _ = unicorn.reg_write(RegisterX86::RAX, 0);
        }
    }
}

pub(super) fn emulate_free_environment_strings_w(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<(), String> {
        let pointer = read_win64_import_argument(unicorn, 0)?;
        let allocation = unicorn
            .get_data_mut()
            .crt_heap
            .remove_environment_strings(pointer)
            .map_err(|error| error.to_string())?;
        if let Err(error) = unicorn.mem_unmap(pointer, allocation.backing_size) {
            // Restore ownership if unmapping unexpectedly fails, so callers can
            // retry and the allocation is still cleaned up with the session.
            let _ = unicorn.get_data_mut().crt_heap.insert(pointer, allocation);
            return Err(format!("FreeEnvironmentStringsW unmap failed: {error}"));
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, 1);
        }
        Err(_) => {
            unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
            let _ = unicorn.reg_write(RegisterX86::RAX, 0);
        }
    }
}

pub(in crate::x64) fn emulate_get_environment_variable_a(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        let name_pointer = read_win64_import_argument(unicorn, 0)?;
        let buffer = read_win64_import_argument(unicorn, 1)?;
        let size = read_win64_import_argument(unicorn, 2)? as u32;
        let name = read_windows_environment_name(unicorn, name_pointer, "GetEnvironmentVariableA")?;
        let Some(value) = guest_environment_value(unicorn.get_data(), &name) else {
            unicorn.get_data_mut().windows_last_error = ERROR_ENVVAR_NOT_FOUND;
            return Ok(0);
        };
        let required = u32::try_from(value.len() + 1)
            .map_err(|_| "GetEnvironmentVariableA value length exceeds DWORD".to_string())?;
        if size < required {
            return Ok(u64::from(required));
        }
        if buffer == 0 {
            return Err("GetEnvironmentVariableA output pointer is null".into());
        }
        let mut terminated = Vec::with_capacity(value.len() + 1);
        terminated.extend_from_slice(&value);
        terminated.push(0);
        if !guest_range_has_permission(unicorn, buffer, terminated.len() as u64, Prot::WRITE)? {
            return Err(format!(
                "environment variable output {buffer:#x} is not writable"
            ));
        }
        unicorn.mem_write(buffer, &terminated).map_err(|error| {
            format!("GetEnvironmentVariableA output {buffer:#x} is not writable: {error}")
        })?;
        Ok(value.len() as u64)
    })();
    match result {
        Ok(returned) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, returned);
        }
        Err(error) => {
            if unicorn.get_data().callback_error.is_none() {
                unicorn.get_data_mut().callback_error = Some(error);
            }
            let _ = unicorn.reg_write(RegisterX86::RAX, 0);
            let _ = unicorn.emu_stop();
        }
    }
}

pub(in crate::x64) fn emulate_get_environment_variable_w(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        let name_pointer = read_win64_import_argument(unicorn, 0)?;
        let buffer = read_win64_import_argument(unicorn, 1)?;
        let size = read_win64_import_argument(unicorn, 2)? as u32;
        if name_pointer == 0 {
            return Err("GetEnvironmentVariableW name pointer is null".into());
        }
        let mut units = Vec::new();
        for index in 0..=MAX_WINDOWS_ENVIRONMENT_NAME_BYTES {
            let address = name_pointer
                .checked_add((index as u64) * 2)
                .ok_or_else(|| "GetEnvironmentVariableW name address overflow".to_string())?;
            let bytes = unicorn
                .mem_read_as_vec(address, 2)
                .map_err(|error| format!("GetEnvironmentVariableW name read failed: {error}"))?;
            let unit = u16::from_le_bytes([bytes[0], bytes[1]]);
            if unit == 0 {
                break;
            }
            if index == MAX_WINDOWS_ENVIRONMENT_NAME_BYTES {
                return Err(format!(
                    "GetEnvironmentVariableW name exceeds {MAX_WINDOWS_ENVIRONMENT_NAME_BYTES} UTF-16 units"
                ));
            }
            units.push(unit);
        }
        let name = String::from_utf16(&units)
            .map_err(|_| "GetEnvironmentVariableW name is invalid UTF-16".to_string())?;
        let Some(value) = guest_environment_value(unicorn.get_data(), name.as_bytes()) else {
            unicorn.get_data_mut().windows_last_error = ERROR_ENVVAR_NOT_FOUND;
            return Ok(0);
        };
        let value: Vec<u16> = value.iter().map(|byte| u16::from(*byte)).collect();
        let required = u32::try_from(value.len() + 1)
            .map_err(|_| "GetEnvironmentVariableW value length exceeds DWORD".to_string())?;
        if size < required {
            return Ok(u64::from(required));
        }
        if buffer == 0 {
            return Err("GetEnvironmentVariableW output pointer is null".into());
        }
        let mut terminated = Vec::with_capacity((value.len() + 1) * 2);
        for unit in value.iter().copied().chain(std::iter::once(0)) {
            terminated.extend_from_slice(&unit.to_le_bytes());
        }
        if !guest_range_has_permission(unicorn, buffer, terminated.len() as u64, Prot::WRITE)? {
            return Err(format!(
                "environment variable output {buffer:#x} is not writable"
            ));
        }
        unicorn.mem_write(buffer, &terminated).map_err(|error| {
            format!("GetEnvironmentVariableW output {buffer:#x} is not writable: {error}")
        })?;
        Ok(value.len() as u64)
    })();
    match result {
        Ok(returned) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, returned);
        }
        Err(error) => {
            if unicorn.get_data().callback_error.is_none() {
                unicorn.get_data_mut().callback_error = Some(error);
            }
            let _ = unicorn.reg_write(RegisterX86::RAX, 0);
            let _ = unicorn.emu_stop();
        }
    }
}

pub(super) fn emulate_dupenv_s(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        let output = read_win64_import_argument(unicorn, 0)?;
        let size_output = read_win64_import_argument(unicorn, 1)?;
        let name_pointer = read_win64_import_argument(unicorn, 2)?;
        if output == 0 {
            set_guest_crt_errno(unicorn, 22)?;
            return Ok(22);
        }
        if !guest_range_has_permission(unicorn, output, 8, Prot::WRITE)?
            || (size_output != 0
                && !guest_range_has_permission(unicorn, size_output, 8, Prot::WRITE)?)
        {
            return Err("_dupenv_s output is not writable".into());
        }
        if size_output != 0 && output.abs_diff(size_output) < 8 {
            return Err("_dupenv_s output pointers overlap".into());
        }
        let name = if name_pointer == 0 {
            None
        } else {
            Some(read_windows_environment_name(
                unicorn,
                name_pointer,
                "_dupenv_s",
            )?)
        };
        unicorn
            .mem_write(output, &0u64.to_le_bytes())
            .map_err(|e| e.to_string())?;
        if size_output != 0 {
            unicorn
                .mem_write(size_output, &0u64.to_le_bytes())
                .map_err(|e| e.to_string())?;
        }
        let Some(name) = name else {
            set_guest_crt_errno(unicorn, 22)?;
            return Ok(22);
        };
        let Some(mut value) = guest_environment_value(unicorn.get_data(), &name) else {
            return Ok(0);
        };
        value.push(0);
        let size = value.len() as u64;
        let pointer = match allocate_crt_region(unicorn, size) {
            Ok(pointer) => pointer,
            Err(_) => {
                set_guest_crt_errno(unicorn, 12)?;
                return Ok(12);
            }
        };
        let written = (|| -> Result<(), String> {
            unicorn
                .mem_write(pointer, &value)
                .map_err(|e| e.to_string())?;
            unicorn
                .mem_write(output, &pointer.to_le_bytes())
                .map_err(|e| e.to_string())?;
            if size_output != 0 {
                unicorn
                    .mem_write(size_output, &size.to_le_bytes())
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        })();
        if let Err(error) = written {
            let _ = free_crt_region(unicorn, pointer);
            return Err(error);
        }
        Ok(0)
    })();
    finish_guest_stdio(unicorn, result);
}

pub(super) fn emulate_expand_environment_strings_a(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        let source = read_win64_import_argument(unicorn, 0)?;
        let destination = read_win64_import_argument(unicorn, 1)?;
        let capacity = read_win64_import_argument(unicorn, 2)? as u32 as u64;
        if source == 0 {
            unicorn.get_data_mut().windows_last_error = 87;
            return Ok(0);
        }
        let input = read_bounded_crt_c_string(
            unicorn,
            source,
            MAX_CRT_STRING_BYTES,
            "ExpandEnvironmentStringsA",
        )?;
        let input = &input[..input.len() - 1];
        let mut output = Vec::new();
        let mut cursor = 0;
        while cursor < input.len() {
            if input[cursor] == b'%' {
                if let Some(relative) = input[cursor + 1..].iter().position(|b| *b == b'%') {
                    let end = cursor + 1 + relative;
                    if let Some(value) =
                        guest_environment_value(unicorn.get_data(), &input[cursor + 1..end])
                    {
                        output.extend_from_slice(&value);
                    } else {
                        output.extend_from_slice(&input[cursor..=end]);
                    }
                    cursor = end + 1;
                } else {
                    output.extend_from_slice(&input[cursor..]);
                    cursor = input.len();
                }
            } else {
                output.push(input[cursor]);
                cursor += 1;
            }
            if output.len() as u64 >= MAX_CRT_STRING_BYTES {
                return Err("environment expansion exceeds bound".into());
            }
        }
        output.push(0);
        let required = output.len() as u64;
        if capacity < required {
            return Ok(required);
        }
        if destination == 0
            || !guest_range_has_permission(unicorn, destination, required, Prot::WRITE)?
        {
            unicorn.get_data_mut().windows_last_error = 998;
            return Ok(0);
        }
        unicorn
            .mem_write(destination, &output)
            .map_err(|e| e.to_string())?;
        Ok(required)
    })();
    finish_guest_stdio(unicorn, result);
}
