//! Guest Windows thread creation, scheduling, and completion.

use super::crt::{get_guest_crt_errno, release_guest_errno};
use super::dispatch::LegacyWin64Import;
use super::helpers::read_win64_import_argument;
use super::network::release_guest_hostent;
use crate::x64::callbacks::read_vcomp_u64;
use crate::x64::iterate_and_suites::image_executable_address;
use crate::x64::mutex::emulate_windows_kernel_object;
use crate::x64::types::{GuestState, PendingWindowsThread, SchedulerYieldReason, WindowsThread};
use crate::x64::windows_files::finish_windows_file_api;
use crate::x64::{
    BTreeSet, ERROR_INVALID_HANDLE, ERROR_INVALID_PARAMETER, HOST_CREATE_THREAD_CONTINUE,
    MAX_WINDOWS_THREADS, PAGE_SIZE, Prot, RETURN_ADDRESS, RegisterX86, STACK_SIZE, Unicorn,
    WINDOWS_THREAD_HANDLE_BASE, WINDOWS_THREAD_STACK_BASE, WINDOWS_THREAD_STACK_STRIDE,
};

pub(super) fn fail_windows_thread_callback(unicorn: &mut Unicorn<'_, GuestState>, error: String) {
    unicorn.get_data_mut().scheduler_parent_context = None;
    if let Some(pending) = unicorn.get_data_mut().pending_windows_thread.take() {
        let exiting_id = unicorn.get_data().current_windows_thread_id;
        let _ = release_guest_hostent(unicorn, exiting_id);
        let _ = release_guest_errno(unicorn, exiting_id);
        let stack = unicorn
            .get_data()
            .windows_threads
            .get(&pending.handle)
            .filter(|thread| thread.stack_mapped)
            .map(|thread| (thread.stack_base, thread.stack_size));
        if let Some((stack_base, stack_size)) = stack {
            let _ = unicorn.mem_unmap(stack_base, stack_size);
            if let Some(thread) = unicorn
                .get_data_mut()
                .windows_threads
                .get_mut(&pending.handle)
            {
                thread.stack_mapped = false;
            }
        }
        restore_windows_thread_context(unicorn.get_data_mut(), &pending);
        let _ = unicorn.mem_write(0x08, &pending.caller_teb_stack);
    }
    if unicorn.get_data().callback_error.is_none() {
        unicorn.get_data_mut().callback_error = Some(error);
    }
    let _ = unicorn.reg_write(RegisterX86::RAX, 0);
    let _ = unicorn.emu_stop();
}

pub(in crate::x64) fn restore_windows_thread_context(
    state: &mut GuestState,
    pending: &PendingWindowsThread,
) {
    for (index, value) in &pending.caller_tls_values {
        if let Some(slot) = state.windows_tls_slots.get_mut(index) {
            *slot = *value;
        }
    }
    for (index, value) in &mut state.windows_tls_slots {
        if !pending.caller_tls_values.contains_key(index) {
            *value = 0;
        }
    }
    for (index, slot) in &mut state.windows_fls_slots {
        if let Some(value) = pending.caller_fls_values.get(index) {
            slot.value = *value;
        } else {
            slot.value = 0;
        }
    }
    state.windows_last_error = pending.caller_last_error;
    state.crt_errno = pending.caller_crt_errno;
    state.windows_thread_error_mode = pending.caller_thread_error_mode;
    state.current_windows_thread_id = pending.caller_thread_id;
}

pub(in crate::x64) fn continue_windows_thread(
    unicorn: &mut Unicorn<'_, GuestState>,
    _: u64,
    _: u32,
) {
    let result = (|| -> Result<(), String> {
        let rsp = unicorn
            .reg_read(RegisterX86::RSP)
            .map_err(|error| format!("CreateThread callback stack read failed: {error}"))?;
        let mut pending = unicorn
            .get_data_mut()
            .pending_windows_thread
            .take()
            .ok_or_else(|| "CreateThread continuation has no pending callback".to_string())?;
        unicorn.get_data_mut().pending_windows_thread = Some(pending.clone());
        if rsp != pending.callback_return_rsp {
            return Err(format!(
                "CreateThread callback stack {rsp:#x} does not match {:#x}",
                pending.callback_return_rsp
            ));
        }
        if pending.exit_code.is_none() {
            pending.exit_code =
                Some(unicorn.reg_read(RegisterX86::RAX).map_err(|error| {
                    format!("CreateThread callback exit code read failed: {error}")
                })? as u32);
        }
        const MAX_FLS_DESTRUCTOR_PASSES: u32 = 4;
        loop {
            let candidate = unicorn
                .get_data()
                .windows_fls_slots
                .iter()
                .find(|(index, slot)| {
                    slot.callback != 0 && slot.value != 0 && !pending.fls_processed.contains(index)
                })
                .map(|(index, slot)| (*index, slot.callback, slot.value));
            if let Some((index, callback, value)) = candidate {
                unicorn
                    .get_data_mut()
                    .windows_fls_slots
                    .get_mut(&index)
                    .expect("observed FLS slot")
                    .value = 0;
                pending.fls_processed.insert(index);
                let callback_rsp = pending.callback_return_rsp - 8;
                unicorn
                    .mem_write(callback_rsp, &HOST_CREATE_THREAD_CONTINUE.to_le_bytes())
                    .map_err(|error| {
                        format!("FLS destructor continuation write failed: {error}")
                    })?;
                unicorn
                    .reg_write(RegisterX86::RSP, callback_rsp)
                    .map_err(|error| format!("FLS destructor stack write failed: {error}"))?;
                unicorn
                    .reg_write(RegisterX86::RCX, value)
                    .map_err(|error| format!("FLS destructor value write failed: {error}"))?;
                unicorn
                    .reg_write(RegisterX86::R11, callback)
                    .map_err(|error| format!("FLS destructor target write failed: {error}"))?;
                unicorn.get_data_mut().pending_windows_thread = Some(pending);
                return Ok(());
            }
            let needs_another_pass = unicorn
                .get_data()
                .windows_fls_slots
                .values()
                .any(|slot| slot.callback != 0 && slot.value != 0);
            if !needs_another_pass {
                break;
            }
            if pending.fls_pass >= MAX_FLS_DESTRUCTOR_PASSES {
                return Err(format!(
                    "guest thread FLS destructors exceeded {MAX_FLS_DESTRUCTOR_PASSES} passes"
                ));
            }
            pending.fls_pass += 1;
            pending.fls_processed.clear();
        }
        let exit_code = pending.exit_code.expect("thread entry completed");
        let exiting_id = unicorn.get_data().current_windows_thread_id;
        release_guest_hostent(unicorn, exiting_id)?;
        release_guest_errno(unicorn, exiting_id)?;
        unicorn.get_data_mut().windows_objects.abandon(exiting_id);
        let (stack_base, stack_size) = {
            let thread = unicorn
                .get_data_mut()
                .windows_threads
                .get_mut(&pending.handle)
                .ok_or_else(|| format!("CreateThread handle {:#x} disappeared", pending.handle))?;
            thread.completed = true;
            thread.suspended = false;
            thread.exit_code = exit_code;
            thread.stack_mapped = false;
            (thread.stack_base, thread.stack_size)
        };
        unicorn
            .mem_unmap(stack_base, stack_size)
            .map_err(|error| format!("CreateThread stack unmap failed: {error}"))?;
        unicorn
            .mem_write(0x08, &pending.caller_teb_stack)
            .map_err(|error| format!("CreateThread TEB stack restore failed: {error}"))?;
        let thread = unicorn
            .get_data()
            .windows_threads
            .get(&pending.handle)
            .expect("thread remains recorded");
        let remove_closed = !thread.handle_open;
        restore_windows_thread_context(unicorn.get_data_mut(), &pending);
        if remove_closed {
            unicorn
                .get_data_mut()
                .windows_threads
                .remove(&pending.handle);
        }
        unicorn.get_data_mut().pending_windows_thread = None;
        unicorn
            .reg_write(RegisterX86::RSP, pending.continuation_rsp)
            .map_err(|error| format!("CreateThread final stack write failed: {error}"))?;
        unicorn
            .reg_write(RegisterX86::R11, pending.return_address)
            .map_err(|error| format!("CreateThread return target write failed: {error}"))?;
        unicorn
            .reg_write(RegisterX86::RAX, pending.completion_return)
            .map_err(|error| format!("CreateThread return value write failed: {error}"))?;
        if unicorn.get_data().scheduler_resume_active {
            unicorn.get_data_mut().scheduler_resume_active = false;
            unicorn.get_data_mut().scheduler_child_completed = true;
            unicorn
                .reg_write(RegisterX86::RIP, pending.return_address)
                .map_err(|error| {
                    format!("CreateThread completed scheduler target failed: {error}")
                })?;
            unicorn
                .emu_stop()
                .map_err(|error| format!("CreateThread scheduler stop failed: {error}"))?;
        } else {
            unicorn.get_data_mut().scheduler_parent_context = None;
        }
        Ok(())
    })();
    if let Err(error) = result {
        fail_windows_thread_callback(unicorn, error);
    }
}

fn dispatch_windows_thread(
    unicorn: &mut Unicorn<'_, GuestState>,
    handle: u64,
    return_address: u64,
    continuation_rsp: u64,
    completion_return: u64,
) -> Result<(), String> {
    if unicorn.get_data().pending_windows_thread.is_some() {
        return Err("nested CreateThread execution is unsupported".into());
    }
    let mut caller_context = unicorn
        .context_init()
        .map_err(|error| format!("CreateThread caller context save failed: {error}"))?;
    caller_context
        .reg_write(RegisterX86::RIP, return_address)
        .map_err(|error| format!("CreateThread caller context target failed: {error}"))?;
    caller_context
        .reg_write(RegisterX86::RSP, continuation_rsp)
        .map_err(|error| format!("CreateThread caller context stack failed: {error}"))?;
    caller_context
        .reg_write(RegisterX86::RAX, completion_return)
        .map_err(|error| format!("CreateThread caller context result failed: {error}"))?;
    let (id, start, parameter, stack_base, stack_size) = unicorn
        .get_data()
        .windows_threads
        .get(&handle)
        .filter(|thread| thread.handle_open)
        .map(|thread| {
            (
                thread.id,
                thread.start,
                thread.parameter,
                thread.stack_base,
                thread.stack_size,
            )
        })
        .ok_or_else(|| format!("CreateThread handle {handle:#x} is stale"))?;
    let caller_tls_values = unicorn.get_data().windows_tls_slots.clone();
    let caller_fls_values = unicorn
        .get_data()
        .windows_fls_slots
        .iter()
        .map(|(index, slot)| (*index, slot.value))
        .collect();
    let mut caller_teb_stack = [0u8; 16];
    unicorn
        .mem_read(0x08, &mut caller_teb_stack)
        .map_err(|error| format!("CreateThread TEB stack read failed: {error}"))?;
    let callback_rsp = ((stack_base + stack_size) - 0x108) | 8;
    let pending = PendingWindowsThread {
        handle,
        return_address,
        continuation_rsp,
        callback_return_rsp: callback_rsp + 8,
        caller_tls_values,
        caller_fls_values,
        caller_last_error: unicorn.get_data().windows_last_error,
        caller_crt_errno: get_guest_crt_errno(unicorn)?,
        caller_thread_error_mode: unicorn.get_data().windows_thread_error_mode,
        caller_thread_id: unicorn.get_data().current_windows_thread_id,
        completion_return,
        caller_teb_stack,
        exit_code: None,
        fls_pass: 1,
        fls_processed: BTreeSet::new(),
    };
    unicorn.get_data_mut().pending_windows_thread = Some(pending);
    unicorn.get_data_mut().scheduler_parent_context = Some(caller_context);
    for value in unicorn.get_data_mut().windows_tls_slots.values_mut() {
        *value = 0;
    }
    for slot in unicorn.get_data_mut().windows_fls_slots.values_mut() {
        slot.value = 0;
    }
    unicorn.get_data_mut().windows_last_error = 0;
    unicorn.get_data_mut().crt_errno = 0;
    unicorn.get_data_mut().windows_thread_error_mode = 0;
    unicorn.get_data_mut().current_windows_thread_id = id;
    unicorn
        .mem_write(callback_rsp, &HOST_CREATE_THREAD_CONTINUE.to_le_bytes())
        .map_err(|error| format!("CreateThread continuation write failed: {error}"))?;
    let mut teb_stack = [0u8; 16];
    teb_stack[0..8].copy_from_slice(&(stack_base + stack_size).to_le_bytes());
    teb_stack[8..16].copy_from_slice(&stack_base.to_le_bytes());
    unicorn
        .mem_write(0x08, &teb_stack)
        .map_err(|error| format!("CreateThread TEB stack write failed: {error}"))?;
    unicorn
        .reg_write(RegisterX86::RSP, callback_rsp)
        .map_err(|error| format!("CreateThread callback stack write failed: {error}"))?;
    unicorn
        .reg_write(RegisterX86::RCX, parameter)
        .map_err(|error| format!("CreateThread callback parameter write failed: {error}"))?;
    unicorn
        .reg_write(RegisterX86::R11, start)
        .map_err(|error| format!("CreateThread callback target write failed: {error}"))?;
    Ok(())
}

pub(super) fn emulate_switch_to_thread(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<(), String> {
        let rsp = unicorn
            .reg_read(RegisterX86::RSP)
            .map_err(|error| format!("SwitchToThread stack read failed: {error}"))?;
        let return_address = read_vcomp_u64(unicorn, rsp)?;
        unicorn
            .reg_write(RegisterX86::RSP, rsp + 8)
            .map_err(|error| format!("SwitchToThread stack advance failed: {error}"))?;
        unicorn
            .reg_write(RegisterX86::RIP, return_address)
            .map_err(|error| format!("SwitchToThread return target failed: {error}"))?;
        let yielded = unicorn.get_data().pending_windows_thread.is_some()
            || unicorn.get_data().scheduler_ready_hint;
        unicorn
            .reg_write(RegisterX86::RAX, u64::from(yielded))
            .map_err(|error| format!("SwitchToThread return value failed: {error}"))?;
        unicorn.get_data_mut().scheduler_yield_reason = Some(SchedulerYieldReason::Voluntary);
        unicorn.get_data_mut().scheduler_resume_rip = return_address;
        unicorn
            .emu_stop()
            .map_err(|error| format!("SwitchToThread scheduler stop failed: {error}"))
    })();
    if let Err(error) = result {
        fail_windows_thread_callback(unicorn, error);
    }
}

pub(in crate::x64) fn emulate_create_thread(unicorn: &mut Unicorn<'_, GuestState>) {
    const CREATE_SUSPENDED: u32 = 0x0000_0004;
    const STACK_SIZE_PARAM_IS_A_RESERVATION: u32 = 0x0001_0000;
    const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
    let result = (|| -> Result<(), String> {
        let security_attributes = read_win64_import_argument(unicorn, 0)?;
        let stack_size = read_win64_import_argument(unicorn, 1)?;
        let start = read_win64_import_argument(unicorn, 2)?;
        let parameter = read_win64_import_argument(unicorn, 3)?;
        let flags = read_win64_import_argument(unicorn, 4)? as u32;
        let thread_id_output = read_win64_import_argument(unicorn, 5)?;
        if security_attributes != 0 {
            return Err("CreateThread security attributes are unsupported".into());
        }
        if stack_size > STACK_SIZE {
            return Err(format!(
                "CreateThread stack reservation {stack_size:#x} exceeds bounded guest stack {STACK_SIZE:#x}"
            ));
        }
        if flags & !(CREATE_SUSPENDED | STACK_SIZE_PARAM_IS_A_RESERVATION) != 0 {
            return Err(format!("CreateThread flags {flags:#x} are unsupported"));
        }
        if !image_executable_address(unicorn.get_data(), start) {
            return Err(format!(
                "CreateThread start routine {start:#x} is outside the executable image"
            ));
        }
        let rsp = unicorn
            .reg_read(RegisterX86::RSP)
            .map_err(|error| format!("CreateThread stack read failed: {error}"))?;
        let return_address = read_vcomp_u64(unicorn, rsp)
            .map_err(|error| format!("CreateThread return address read failed: {error}"))?;
        if flags & CREATE_SUSPENDED == 0
            && return_address != RETURN_ADDRESS
            && !image_executable_address(unicorn.get_data(), return_address)
        {
            return Err(format!(
                "CreateThread caller return {return_address:#x} is outside the executable image"
            ));
        }
        if thread_id_output != 0 {
            let output_end = thread_id_output
                .checked_add(3)
                .ok_or_else(|| "CreateThread thread-id output range overflows".to_string())?;
            let regions = unicorn
                .mem_regions()
                .map_err(|error| format!("CreateThread memory-map query failed: {error}"))?;
            let mut cursor = thread_id_output;
            while cursor <= output_end {
                let region = regions
                    .iter()
                    .find(|region| {
                        region.begin <= cursor
                            && cursor <= region.end
                            && region.perms & Prot::WRITE.0 as u32 != 0
                    })
                    .ok_or_else(|| {
                        format!(
                            "CreateThread thread-id output {thread_id_output:#x}..={output_end:#x} is not fully writable"
                        )
                    })?;
                if region.end >= output_end {
                    break;
                }
                cursor = region
                    .end
                    .checked_add(1)
                    .ok_or_else(|| "CreateThread writable region overflows".to_string())?;
            }
        }
        if unicorn.get_data().windows_threads.len() >= MAX_WINDOWS_THREADS {
            unicorn.get_data_mut().windows_last_error = ERROR_NOT_ENOUGH_MEMORY;
            unicorn
                .reg_write(RegisterX86::RAX, 0)
                .map_err(|error| format!("CreateThread limit return failed: {error}"))?;
            return Ok(());
        }
        let id = unicorn.get_data().next_windows_thread_id;
        let handle = WINDOWS_THREAD_HANDLE_BASE
            .checked_add(u64::from(id) * 0x10)
            .ok_or_else(|| "CreateThread handle overflow".to_string())?;
        let next_id = id
            .checked_add(1)
            .ok_or_else(|| "CreateThread id space exhausted".to_string())?;
        let suspended = flags & CREATE_SUSPENDED != 0;
        let requested_stack = if stack_size == 0 {
            STACK_SIZE
        } else if flags & STACK_SIZE_PARAM_IS_A_RESERVATION != 0 {
            stack_size.max(PAGE_SIZE)
        } else {
            STACK_SIZE
        };
        let mapped_stack_size = requested_stack
            .checked_add(PAGE_SIZE - 1)
            .map(|size| size & !(PAGE_SIZE - 1))
            .ok_or_else(|| "CreateThread stack size overflow".to_string())?;
        let stack_slot = (0..MAX_WINDOWS_THREADS)
            .find(|slot| {
                let base = WINDOWS_THREAD_STACK_BASE + (*slot as u64) * WINDOWS_THREAD_STACK_STRIDE;
                !unicorn
                    .get_data()
                    .windows_threads
                    .values()
                    .any(|thread| thread.stack_base == base)
            })
            .ok_or_else(|| "CreateThread stack slots exhausted".to_string())?;
        let thread_stack_base =
            WINDOWS_THREAD_STACK_BASE + (stack_slot as u64) * WINDOWS_THREAD_STACK_STRIDE;
        unicorn
            .mem_map(
                thread_stack_base,
                mapped_stack_size,
                Prot::READ | Prot::WRITE,
            )
            .map_err(|error| format!("CreateThread stack map failed: {error}"))?;
        if thread_id_output != 0 {
            if let Err(error) = unicorn.mem_write(thread_id_output, &id.to_le_bytes()) {
                let _ = unicorn.mem_unmap(thread_stack_base, mapped_stack_size);
                return Err(format!(
                    "CreateThread thread-id output {thread_id_output:#x} is not writable: {error}"
                ));
            }
        }
        unicorn.get_data_mut().windows_threads.insert(
            handle,
            WindowsThread {
                id,
                start,
                parameter,
                suspended,
                completed: false,
                exit_code: 0,
                handle_open: true,
                stack_base: thread_stack_base,
                stack_size: mapped_stack_size,
                stack_mapped: true,
            },
        );
        unicorn.get_data_mut().next_windows_thread_id = next_id;
        if suspended {
            unicorn
                .reg_write(RegisterX86::RAX, handle)
                .map_err(|error| format!("CreateThread suspended return failed: {error}"))?;
            unicorn
                .reg_write(RegisterX86::RSP, rsp + 8)
                .map_err(|error| format!("CreateThread suspended stack advance failed: {error}"))?;
            unicorn
                .reg_write(RegisterX86::R11, return_address)
                .map_err(|error| format!("CreateThread suspended return target failed: {error}"))?;
            return Ok(());
        }
        dispatch_windows_thread(unicorn, handle, return_address, rsp + 8, handle)
    })();
    if let Err(error) = result {
        unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
        fail_windows_thread_callback(unicorn, error);
    }
}

pub(super) fn emulate_resume_thread(unicorn: &mut Unicorn<'_, GuestState>) {
    const THREAD_ERROR: u64 = u32::MAX as u64;
    let result = (|| -> Result<(), String> {
        let handle = read_win64_import_argument(unicorn, 0)?;
        match unicorn
            .get_data()
            .windows_threads
            .get(&handle)
            .filter(|thread| thread.handle_open)
        {
            Some(thread) if thread.suspended && !thread.completed => {}
            Some(_) => {
                unicorn.reg_write(RegisterX86::RAX, 0).map_err(|error| {
                    format!("ResumeThread already-running return failed: {error}")
                })?;
                let rsp = unicorn
                    .reg_read(RegisterX86::RSP)
                    .map_err(|error| format!("ResumeThread stack read failed: {error}"))?;
                let return_address = read_vcomp_u64(unicorn, rsp)?;
                unicorn
                    .reg_write(RegisterX86::RSP, rsp + 8)
                    .map_err(|error| format!("ResumeThread stack advance failed: {error}"))?;
                unicorn
                    .reg_write(RegisterX86::R11, return_address)
                    .map_err(|error| format!("ResumeThread return target failed: {error}"))?;
                return Ok(());
            }
            None => {
                unicorn.get_data_mut().windows_last_error = ERROR_INVALID_HANDLE;
                unicorn
                    .reg_write(RegisterX86::RAX, THREAD_ERROR)
                    .map_err(|error| {
                        format!("ResumeThread invalid-handle return failed: {error}")
                    })?;
                let rsp = unicorn
                    .reg_read(RegisterX86::RSP)
                    .map_err(|error| format!("ResumeThread stack read failed: {error}"))?;
                let return_address = read_vcomp_u64(unicorn, rsp)?;
                unicorn
                    .reg_write(RegisterX86::RSP, rsp + 8)
                    .map_err(|error| format!("ResumeThread stack advance failed: {error}"))?;
                unicorn
                    .reg_write(RegisterX86::R11, return_address)
                    .map_err(|error| format!("ResumeThread return target failed: {error}"))?;
                return Ok(());
            }
        }
        let rsp = unicorn
            .reg_read(RegisterX86::RSP)
            .map_err(|error| format!("ResumeThread stack read failed: {error}"))?;
        let return_address = read_vcomp_u64(unicorn, rsp)?;
        dispatch_windows_thread(unicorn, handle, return_address, rsp + 8, 1)
    })();
    if let Err(error) = result {
        fail_windows_thread_callback(unicorn, error);
    }
}

pub(super) fn emulate_windows_thread_lifecycle(
    unicorn: &mut Unicorn<'_, GuestState>,
    operation: LegacyWin64Import,
) {
    const WAIT_OBJECT_0: u64 = 0;
    const WAIT_TIMEOUT: u64 = 258;
    const WAIT_FAILED: u64 = u32::MAX as u64;
    let handle = read_win64_import_argument(unicorn, 0).unwrap_or_default();
    if operation == LegacyWin64Import::CloseHandle
        && unicorn
            .get_data()
            .guest_files
            .windows_files
            .contains_key(&handle)
    {
        let result = match unicorn
            .get_data_mut()
            .guest_files
            .close_windows_asset(handle)
        {
            Ok(()) => Ok((1, 0)),
            Err(error) => Ok((0, error)),
        };
        finish_windows_file_api(unicorn, result);
        return;
    }
    if unicorn
        .get_data()
        .windows_objects
        .handles
        .contains_key(&handle)
        && matches!(
            operation,
            LegacyWin64Import::WaitForSingleObject
                | LegacyWin64Import::WaitForSingleObjectEx
                | LegacyWin64Import::CloseHandle
        )
    {
        emulate_windows_kernel_object(unicorn, operation);
        return;
    }
    let returned = match operation {
        LegacyWin64Import::WaitForSingleObject | LegacyWin64Import::WaitForSingleObjectEx => {
            let handle = read_win64_import_argument(unicorn, 0).unwrap_or_default();
            let timeout = read_win64_import_argument(unicorn, 1).unwrap_or_default() as u32;
            if operation == LegacyWin64Import::WaitForSingleObjectEx {
                let _ = read_win64_import_argument(unicorn, 2);
            }
            match unicorn
                .get_data()
                .windows_threads
                .get(&handle)
                .filter(|thread| thread.handle_open)
            {
                Some(thread) if thread.completed => WAIT_OBJECT_0,
                Some(_) if timeout == 0 => WAIT_TIMEOUT,
                Some(_)
                    if (unicorn.get_data().scheduler_ready_hint
                        || !unicorn.get_data().scheduler_woken_threads.is_empty())
                        && unicorn.get_data().pending_windows_thread.is_none() =>
                {
                    let parked = (|| -> Result<(), String> {
                        let rsp = unicorn
                            .reg_read(RegisterX86::RSP)
                            .map_err(|error| format!("thread wait stack read failed: {error}"))?;
                        let return_address = read_vcomp_u64(unicorn, rsp)?;
                        unicorn
                            .reg_write(RegisterX86::RSP, rsp + 8)
                            .map_err(|error| {
                                format!("thread wait stack advance failed: {error}")
                            })?;
                        unicorn
                            .reg_write(RegisterX86::RIP, return_address)
                            .map_err(|error| {
                                format!("thread wait return advance failed: {error}")
                            })?;
                        unicorn.get_data_mut().scheduler_yield_reason =
                            Some(SchedulerYieldReason::Voluntary);
                        unicorn.get_data_mut().scheduler_resume_rip = return_address;
                        unicorn
                            .emu_stop()
                            .map_err(|error| format!("thread wait scheduler stop failed: {error}"))
                    })();
                    if let Err(error) = parked {
                        unicorn.get_data_mut().callback_error = Some(error);
                        let _ = unicorn.emu_stop();
                        WAIT_FAILED
                    } else {
                        WAIT_OBJECT_0
                    }
                }
                Some(_) => {
                    let event_waits = unicorn
                        .get_data()
                        .windows_objects
                        .events
                        .values()
                        .filter(|event| !event.waiters.is_empty())
                        .map(|event| {
                            format!(
                                "name={:?},manual_reset={},signaled={},waiters={:?}",
                                event.name, event.manual_reset, event.signaled, event.waiters
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("; ");
                    let address_waits = format!("{:?}", unicorn.get_data().windows_address_waiters);
                    let srw_waits = unicorn
                        .get_data()
                        .windows_srw_locks
                        .iter()
                        .filter(|(_, lock)| !lock.waiters.is_empty())
                        .map(|(address, lock)| format!("{address:#x}:{:?}", lock.waiters))
                        .collect::<Vec<_>>()
                        .join("; ");
                    let thread_states = unicorn
                        .get_data()
                        .windows_threads
                        .iter()
                        .map(|(thread_handle, thread)| {
                            format!(
                                "{thread_handle:#x}:id={},suspended={},completed={},open={}",
                                thread.id, thread.suspended, thread.completed, thread.handle_open
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("; ");
                    unicorn.get_data_mut().callback_error = Some(format!(
                        "thread {} blocking wait on incomplete guest thread {handle:#x} has no runnable peer; threads: [{thread_states}]; event waits: [{event_waits}]; address waits: {address_waits}; SRW waits: [{srw_waits}]",
                        unicorn.get_data().current_windows_thread_id
                    ));
                    let _ = unicorn.emu_stop();
                    WAIT_FAILED
                }
                None => {
                    unicorn.get_data_mut().windows_last_error = ERROR_INVALID_HANDLE;
                    WAIT_FAILED
                }
            }
        }
        LegacyWin64Import::CloseHandle => {
            let handle = read_win64_import_argument(unicorn, 0).unwrap_or_default();
            match unicorn
                .get_data()
                .windows_threads
                .get(&handle)
                .filter(|thread| thread.handle_open)
            {
                Some(thread) if thread.completed => {
                    unicorn.get_data_mut().windows_threads.remove(&handle);
                    1
                }
                Some(_) => {
                    unicorn
                        .get_data_mut()
                        .windows_threads
                        .get_mut(&handle)
                        .expect("observed thread")
                        .handle_open = false;
                    1
                }
                None => {
                    unicorn.get_data_mut().windows_last_error = ERROR_INVALID_HANDLE;
                    0
                }
            }
        }
        LegacyWin64Import::SetThreadStackGuarantee => {
            let output = read_win64_import_argument(unicorn, 0).unwrap_or_default();
            let mut bytes = [0u8; 4];
            if output == 0 || unicorn.mem_read(output, &mut bytes).is_err() {
                unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
                0
            } else {
                let requested = u32::from_le_bytes(bytes);
                if u64::from(requested) > STACK_SIZE {
                    unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
                    0
                } else if unicorn.mem_write(output, &0u32.to_le_bytes()).is_err() {
                    unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
                    0
                } else {
                    1
                }
            }
        }
        _ => 0,
    };
    let _ = unicorn.reg_write(RegisterX86::RAX, returned);
}

// ExitThread skips the caller's stack frames and enters the same owned-thread
// completion path as returning from the start routine. DLL thread notifications
// are a pre-existing gap in that common path; this does not claim to add them.
pub(super) fn guest_exit_thread(unicorn: &mut Unicorn<'_, GuestState>) -> Result<(), String> {
    let exit_code = read_win64_import_argument(unicorn, 0)? as u32;
    let state = unicorn.get_data();
    let pending = state.pending_windows_thread.as_ref().ok_or_else(|| {
        format!(
            "ExitThread on the host-dispatched root thread is unsupported (exit code {exit_code})"
        )
    })?;
    let thread = state
        .windows_threads
        .get(&pending.handle)
        .ok_or_else(|| "ExitThread pending thread handle is missing".to_string())?;
    if thread.id != state.current_windows_thread_id || thread.completed || !thread.stack_mapped {
        return Err("ExitThread does not own the active guest thread".into());
    }
    if pending.exit_code.is_some() {
        return Err("ExitThread from a thread cleanup callback is unsupported".into());
    }
    let return_rsp = pending.callback_return_rsp;
    unicorn
        .reg_write(RegisterX86::RSP, return_rsp)
        .map_err(|error| format!("ExitThread completion stack: {error}"))?;
    unicorn
        .reg_write(RegisterX86::RAX, u64::from(exit_code))
        .map_err(|error| format!("ExitThread exit code: {error}"))?;
    unicorn
        .reg_write(RegisterX86::R11, HOST_CREATE_THREAD_CONTINUE)
        .map_err(|error| format!("ExitThread completion target: {error}"))?;
    Ok(())
}
