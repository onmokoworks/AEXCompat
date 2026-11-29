//! CRT initialization, on-exit sequences, exception state, and per-thread errno.

use super::dispatch::LegacyWin64Import;
use super::helpers::{guest_range_has_permission, read_win64_import_argument};
use crate::x64::callbacks::read_vcomp_u64;
use crate::x64::iterate_and_suites::image_executable_address;
use crate::x64::types::{GuestState, PendingCrtInitterm};
use crate::x64::{
    HOST_CRT_INITTERM_CONTINUE, MAX_CRT_INITIALIZERS, MAX_CRT_ONEXIT_TABLES,
    MSVCP_EXCEPTION_PTR_BYTES, PAGE_SIZE, Prot, RETURN_ADDRESS, RegisterX86, Unicorn,
};

fn fail_crt_initterm(unicorn: &mut Unicorn<'_, GuestState>, error: String) {
    unicorn.get_data_mut().pending_crt_initterm = None;
    if unicorn.get_data().callback_error.is_none() {
        unicorn.get_data_mut().callback_error = Some(error);
    }
    let _ = unicorn.emu_stop();
}

fn dispatch_crt_initializer(
    unicorn: &mut Unicorn<'_, GuestState>,
    function: u64,
    stack_pointer: u64,
) -> Result<(), String> {
    let call_rsp = stack_pointer
        .checked_sub(8)
        .ok_or_else(|| "CRT initializer stack underflow".to_string())?;
    unicorn
        .mem_write(call_rsp, &HOST_CRT_INITTERM_CONTINUE.to_le_bytes())
        .map_err(|error| format!("CRT initializer continuation stack write failed: {error}"))?;
    unicorn
        .reg_write(RegisterX86::RSP, call_rsp)
        .map_err(|error| format!("CRT initializer stack register write failed: {error}"))?;
    unicorn
        .reg_write(RegisterX86::R11, function)
        .map_err(|error| format!("CRT initializer target register write failed: {error}"))
}

fn finish_crt_initterm(
    unicorn: &mut Unicorn<'_, GuestState>,
    pending: PendingCrtInitterm,
    returned: u64,
) -> Result<(), String> {
    unicorn
        .reg_write(RegisterX86::RSP, pending.continuation_rsp)
        .map_err(|error| format!("CRT initializer final stack write failed: {error}"))?;
    unicorn
        .reg_write(RegisterX86::R11, pending.return_address)
        .map_err(|error| format!("CRT initializer return target write failed: {error}"))?;
    unicorn
        .reg_write(RegisterX86::RAX, returned)
        .map_err(|error| format!("CRT initializer return value write failed: {error}"))
}

fn start_crt_function_sequence(
    unicorn: &mut Unicorn<'_, GuestState>,
    functions: Vec<u64>,
    stop_on_error: bool,
) -> Result<(), String> {
    if unicorn.get_data().pending_crt_initterm.is_some() {
        return Err("nested CRT function sequence is unsupported".into());
    }
    let rsp = unicorn
        .reg_read(RegisterX86::RSP)
        .map_err(|error| format!("CRT function-sequence stack read failed: {error}"))?;
    let return_address = read_vcomp_u64(unicorn, rsp)
        .map_err(|error| format!("CRT function-sequence return address read failed: {error}"))?;
    if return_address != RETURN_ADDRESS
        && !image_executable_address(unicorn.get_data(), return_address)
    {
        return Err(format!(
            "CRT function-sequence caller return {return_address:#x} is outside the executable image"
        ));
    }
    let continuation_rsp = rsp
        .checked_add(8)
        .ok_or_else(|| "CRT function-sequence continuation stack overflow".to_string())?;
    let mut pending = PendingCrtInitterm {
        functions,
        next: 0,
        return_address,
        continuation_rsp,
        stop_on_error,
    };
    let Some(function) = pending.functions.first().copied() else {
        return finish_crt_initterm(unicorn, pending, 0);
    };
    pending.next = 1;
    unicorn.get_data_mut().pending_crt_initterm = Some(pending);
    dispatch_crt_initializer(unicorn, function, continuation_rsp)
}

pub(super) fn emulate_crt_initterm(unicorn: &mut Unicorn<'_, GuestState>, stop_on_error: bool) {
    let result = (|| -> Result<(), String> {
        let first = read_win64_import_argument(unicorn, 0)?;
        let last = read_win64_import_argument(unicorn, 1)?;
        if first % 8 != 0 || last % 8 != 0 {
            return Err(format!(
                "CRT initializer table bounds {first:#x}..{last:#x} are not pointer-aligned"
            ));
        }
        let byte_count = last.checked_sub(first).ok_or_else(|| {
            format!("CRT initializer table end {last:#x} precedes start {first:#x}")
        })?;
        if byte_count % 8 != 0 {
            return Err("CRT initializer table byte count is not divisible by 8".into());
        }
        let entry_count = usize::try_from(byte_count / 8)
            .map_err(|_| "CRT initializer count does not fit usize".to_string())?;
        if entry_count > MAX_CRT_INITIALIZERS {
            return Err(format!(
                "CRT initializer count {entry_count} exceeds {MAX_CRT_INITIALIZERS}"
            ));
        }
        let bytes = unicorn
            .mem_read_as_vec(first, entry_count * 8)
            .map_err(|error| format!("CRT initializer table read failed: {error}"))?;
        let mut functions = Vec::with_capacity(entry_count);
        for (index, chunk) in bytes.chunks_exact(8).enumerate() {
            let function = u64::from_le_bytes(
                chunk
                    .try_into()
                    .map_err(|_| "CRT initializer entry has wrong size".to_string())?,
            );
            if function == 0 {
                continue;
            }
            if !image_executable_address(unicorn.get_data(), function) {
                return Err(format!(
                    "CRT initializer entry {} target {function:#x} is outside the executable image",
                    index + 1
                ));
            }
            functions.push(function);
        }

        start_crt_function_sequence(unicorn, functions, stop_on_error)
    })();
    if let Err(error) = result {
        fail_crt_initterm(unicorn, error);
    }
}

pub(in crate::x64) fn continue_crt_initterm(unicorn: &mut Unicorn<'_, GuestState>, _: u64, _: u32) {
    let result = (|| -> Result<(), String> {
        let rsp = unicorn
            .reg_read(RegisterX86::RSP)
            .map_err(|error| format!("CRT initializer continuation stack read failed: {error}"))?;
        let returned = unicorn
            .reg_read(RegisterX86::RAX)
            .map_err(|error| format!("CRT initializer result read failed: {error}"))?;
        let mut pending = unicorn
            .get_data_mut()
            .pending_crt_initterm
            .take()
            .ok_or_else(|| "CRT initializer continuation has no pending table".to_string())?;
        if rsp != pending.continuation_rsp {
            return Err(format!(
                "CRT initializer continuation stack {rsp:#x} does not match {:#x}",
                pending.continuation_rsp
            ));
        }
        if pending.stop_on_error && returned as u32 != 0 {
            return finish_crt_initterm(unicorn, pending, returned as u32 as u64);
        }
        if let Some(function) = pending.functions.get(pending.next).copied() {
            pending.next += 1;
            let continuation_rsp = pending.continuation_rsp;
            unicorn.get_data_mut().pending_crt_initterm = Some(pending);
            return dispatch_crt_initializer(unicorn, function, continuation_rsp);
        }
        finish_crt_initterm(unicorn, pending, 0)
    })();
    if let Err(error) = result {
        fail_crt_initterm(unicorn, error);
    }
}

pub(super) fn emulate_crt_onexit(
    unicorn: &mut Unicorn<'_, GuestState>,
    operation: LegacyWin64Import,
) {
    let result = (|| -> Result<(), String> {
        let table = read_win64_import_argument(unicorn, 0)?;
        if table == 0 {
            return Err("CRT onexit table pointer is null".into());
        }
        match operation {
            LegacyWin64Import::CrtInitializeOnexitTable => {
                if unicorn.get_data().crt_onexit_tables.contains_key(&table) {
                    return Err(format!(
                        "CRT onexit table {table:#x} is already initialized"
                    ));
                }
                if unicorn.get_data().crt_onexit_tables.len() >= MAX_CRT_ONEXIT_TABLES {
                    return Err(format!(
                        "CRT onexit table count exceeds {MAX_CRT_ONEXIT_TABLES}"
                    ));
                }
                unicorn.mem_write(table, &[0; 24]).map_err(|error| {
                    format!("CRT onexit table {table:#x} is not writable: {error}")
                })?;
                unicorn
                    .get_data_mut()
                    .crt_onexit_tables
                    .insert(table, Vec::new());
                unicorn
                    .reg_write(RegisterX86::RAX, 0)
                    .map_err(|error| format!("CRT onexit initialize result write failed: {error}"))
            }
            LegacyWin64Import::CrtRegisterOnexitFunction => {
                let function = read_win64_import_argument(unicorn, 1)?;
                if function == 0 || !image_executable_address(unicorn.get_data(), function) {
                    return Err(format!(
                        "CRT onexit function {function:#x} is outside the executable image"
                    ));
                }
                let functions = unicorn
                    .get_data_mut()
                    .crt_onexit_tables
                    .get_mut(&table)
                    .ok_or_else(|| format!("CRT onexit table {table:#x} is not initialized"))?;
                if functions.len() >= MAX_CRT_INITIALIZERS {
                    return Err(format!(
                        "CRT onexit function count exceeds {MAX_CRT_INITIALIZERS}"
                    ));
                }
                functions.push(function);
                unicorn
                    .reg_write(RegisterX86::RAX, 0)
                    .map_err(|error| format!("CRT onexit register result write failed: {error}"))
            }
            LegacyWin64Import::CrtExecuteOnexitTable => {
                let mut functions = unicorn
                    .get_data_mut()
                    .crt_onexit_tables
                    .remove(&table)
                    .ok_or_else(|| format!("CRT onexit table {table:#x} is not initialized"))?;
                functions.reverse();
                start_crt_function_sequence(unicorn, functions, false)
            }
            _ => Err("invalid CRT onexit operation".into()),
        }
    })();
    if let Err(error) = result {
        fail_crt_initterm(unicorn, error);
    }
}

fn read_msvcp_exception_ptr(
    unicorn: &Unicorn<'_, GuestState>,
    address: u64,
    label: &str,
) -> Result<[u8; MSVCP_EXCEPTION_PTR_BYTES], String> {
    if address == 0 {
        return Err(format!("MSVC exception_ptr {label} pointer is null"));
    }
    let mut bytes = [0u8; MSVCP_EXCEPTION_PTR_BYTES];
    unicorn
        .mem_read(address, &mut bytes)
        .map_err(|error| format!("MSVC exception_ptr {label} read failed: {error}"))?;
    Ok(bytes)
}

fn require_null_msvcp_exception_ptr(
    unicorn: &Unicorn<'_, GuestState>,
    address: u64,
    label: &str,
) -> Result<(), String> {
    let bytes = read_msvcp_exception_ptr(unicorn, address, label)?;
    if bytes != [0; MSVCP_EXCEPTION_PTR_BYTES] {
        return Err(format!(
            "MSVC exception_ptr {label} contains an unmodeled non-null exception reference"
        ));
    }
    Ok(())
}

fn write_null_msvcp_exception_ptr(
    unicorn: &mut Unicorn<'_, GuestState>,
    address: u64,
    label: &str,
) -> Result<(), String> {
    if address == 0 {
        return Err(format!("MSVC exception_ptr {label} pointer is null"));
    }
    unicorn
        .mem_write(address, &[0; MSVCP_EXCEPTION_PTR_BYTES])
        .map_err(|error| format!("MSVC exception_ptr {label} write failed: {error}"))
}

pub(in crate::x64) fn emulate_msvcp_exception_ptr(
    unicorn: &mut Unicorn<'_, GuestState>,
    operation: LegacyWin64Import,
) {
    let result = (|| -> Result<(), String> {
        let destination = read_win64_import_argument(unicorn, 0)?;
        match operation {
            LegacyWin64Import::MsvcpExceptionPtrCreate => {
                write_null_msvcp_exception_ptr(unicorn, destination, "create destination")
            }
            LegacyWin64Import::MsvcpExceptionPtrCopy => {
                let source = read_win64_import_argument(unicorn, 1)?;
                require_null_msvcp_exception_ptr(unicorn, source, "copy source")?;
                write_null_msvcp_exception_ptr(unicorn, destination, "copy destination")
            }
            LegacyWin64Import::MsvcpExceptionPtrAssign => {
                let source = read_win64_import_argument(unicorn, 1)?;
                require_null_msvcp_exception_ptr(unicorn, destination, "assign destination")?;
                require_null_msvcp_exception_ptr(unicorn, source, "assign source")?;
                write_null_msvcp_exception_ptr(unicorn, destination, "assign destination")
            }
            LegacyWin64Import::MsvcpExceptionPtrDestroy => {
                require_null_msvcp_exception_ptr(unicorn, destination, "destroy object")?;
                write_null_msvcp_exception_ptr(unicorn, destination, "destroy object")
            }
            LegacyWin64Import::MsvcpExceptionPtrCurrentException => {
                require_null_msvcp_exception_ptr(
                    unicorn,
                    destination,
                    "current-exception destination",
                )?;
                // The single-thread backend has no modeled in-flight SEH/C++
                // exception at this boundary, so the documented result is null.
                write_null_msvcp_exception_ptr(
                    unicorn,
                    destination,
                    "current-exception destination",
                )
            }
            LegacyWin64Import::MsvcpExceptionPtrRethrow => {
                require_null_msvcp_exception_ptr(unicorn, destination, "rethrow source")?;
                Err("MSVC exception_ptr rethrow of null would raise bad_exception; exception transport is not modeled".into())
            }
            _ => Err("invalid MSVC exception_ptr operation".into()),
        }
    })();
    if let Err(error) = result {
        if unicorn.get_data().callback_error.is_none() {
            unicorn.get_data_mut().callback_error = Some(error);
        }
        let _ = unicorn.emu_stop();
    }
    let _ = unicorn.reg_write(RegisterX86::RAX, 0);
}

pub(super) fn emulate_crt_set_terminate(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<(), String> {
        let handler = read_win64_import_argument(unicorn, 0)?;
        if handler != 0 && !image_executable_address(unicorn.get_data(), handler) {
            return Err(format!(
                "CRT terminate handler {handler:#x} is outside the executable image"
            ));
        }
        let previous = unicorn.get_data().crt_terminate_handler;
        unicorn.get_data_mut().crt_terminate_handler = handler;
        unicorn
            .reg_write(RegisterX86::RAX, previous)
            .map_err(|error| format!("CRT set_terminate result write failed: {error}"))
    })();
    if let Err(error) = result {
        if unicorn.get_data().callback_error.is_none() {
            unicorn.get_data_mut().callback_error = Some(error);
        }
        let _ = unicorn.emu_stop();
    }
}

pub(in crate::x64) const CRT_ERRNO_BASE: u64 = 0xb00000000;

const MAX_CRT_ERRNO_SLOTS: u64 = 4096;

pub(in crate::x64) fn get_guest_crt_errno(
    unicorn: &Unicorn<'_, GuestState>,
) -> Result<u32, String> {
    let state = unicorn.get_data();
    if let Some(address) = state
        .crt_errno_buffers
        .get(&state.current_windows_thread_id)
    {
        if !guest_range_has_permission(unicorn, *address, 4, Prot::READ)? {
            return Err("errno storage is not readable".into());
        }
        let mut bytes = [0; 4];
        unicorn
            .mem_read(*address, &mut bytes)
            .map_err(|e| format!("errno read: {e}"))?;
        Ok(u32::from_le_bytes(bytes))
    } else {
        Ok(state.crt_errno)
    }
}

pub(in crate::x64) fn set_guest_crt_errno(
    unicorn: &mut Unicorn<'_, GuestState>,
    value: u32,
) -> Result<(), String> {
    let state = unicorn.get_data();
    if let Some(address) = state
        .crt_errno_buffers
        .get(&state.current_windows_thread_id)
        .copied()
    {
        if !guest_range_has_permission(unicorn, address, 4, Prot::WRITE)? {
            return Err("errno storage is not writable".into());
        }
        unicorn
            .mem_write(address, &value.to_le_bytes())
            .map_err(|e| format!("errno write: {e}"))?;
    }
    unicorn.get_data_mut().crt_errno = value;
    Ok(())
}

pub(super) fn guest_errno_pointer(unicorn: &mut Unicorn<'_, GuestState>) -> Result<u64, String> {
    let thread = unicorn.get_data().current_windows_thread_id;
    if let Some(address) = unicorn.get_data().crt_errno_buffers.get(&thread).copied() {
        if !guest_range_has_permission(unicorn, address, 4, Prot::READ | Prot::WRITE)? {
            return Err("_errno borrowed storage permissions changed".into());
        }
        return Ok(address);
    }
    let value = unicorn.get_data().crt_errno;
    let address = (0..MAX_CRT_ERRNO_SLOTS)
        .map(|slot| CRT_ERRNO_BASE + slot * PAGE_SIZE)
        .find(|address| {
            !unicorn
                .get_data()
                .crt_errno_buffers
                .values()
                .any(|used| used == address)
        })
        .ok_or("_errno thread storage exhausted")?;
    unicorn
        .mem_map(address, PAGE_SIZE, Prot::READ | Prot::WRITE)
        .map_err(|e| format!("_errno allocation: {e}"))?;
    if let Err(error) = unicorn.mem_write(address, &value.to_le_bytes()) {
        let _ = unicorn.mem_unmap(address, PAGE_SIZE);
        return Err(format!("_errno initial value: {error}"));
    }
    unicorn
        .get_data_mut()
        .crt_errno_buffers
        .insert(thread, address);
    Ok(address)
}

pub(super) fn release_guest_errno(
    unicorn: &mut Unicorn<'_, GuestState>,
    thread: u32,
) -> Result<(), String> {
    if let Some(address) = unicorn.get_data().crt_errno_buffers.get(&thread).copied() {
        unicorn
            .mem_unmap(address, PAGE_SIZE)
            .map_err(|e| format!("_errno release: {e}"))?;
        unicorn.get_data_mut().crt_errno_buffers.remove(&thread);
    }
    unicorn.get_data_mut().crt_random_states.remove(&thread);
    Ok(())
}
