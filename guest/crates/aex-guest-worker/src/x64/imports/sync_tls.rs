//! Critical sections, SRW locks, condition variables, address waits, and TLS/FLS.

use super::dispatch::LegacyWin64Import;
use super::helpers::{guest_range_has_permission, read_win64_import_argument};
use crate::x64::callbacks::read_vcomp_u64;
use crate::x64::files::finish_guest_stdio;
use crate::x64::iterate_and_suites::image_executable_address;
use crate::x64::types::{
    GuestState, PendingFlsFree, SchedulerMainWait, SchedulerYieldReason, WindowsFlsSlot,
    WindowsSrwLock,
};
use crate::x64::{
    ERROR_INVALID_PARAMETER, GuestError, HOST_DYNAMIC_FLS_ALLOC, HOST_FLS_FREE_CONTINUE,
    HOST_INITIALIZE_CONDITION_VARIABLE, HOST_SLEEP_CONDITION_VARIABLE_CS,
    HOST_WAKE_ALL_CONDITION_VARIABLE, HOST_WAKE_CONDITION_VARIABLE,
    MAX_WINDOWS_ADDRESS_WAIT_LOCATIONS, MAX_WINDOWS_ADDRESS_WAITERS_PER_LOCATION,
    MAX_WINDOWS_CONDITION_VARIABLES, MAX_WINDOWS_CRITICAL_SECTION_RECURSION,
    MAX_WINDOWS_CRITICAL_SECTIONS, MAX_WINDOWS_FLS_SLOTS, MAX_WINDOWS_SRW_LOCKS,
    MAX_WINDOWS_SRW_WAITERS, MAX_WINDOWS_THREADS, MAX_WINDOWS_TLS_SLOTS, Prot, RETURN_ADDRESS,
    RegisterX86, Unicorn, WINDOWS_CRITICAL_SECTION_BYTES, uc,
};

pub(super) fn emulate_windows_critical_section(
    unicorn: &mut Unicorn<'_, GuestState>,
    operation: LegacyWin64Import,
) {
    let result = (|| -> Result<u64, String> {
        let address = read_win64_import_argument(unicorn, 0)?;
        if address == 0 {
            if matches!(operation, LegacyWin64Import::InitializeCriticalSectionEx) {
                unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
                return Ok(0);
            }
            return Err("Windows critical-section pointer is null".into());
        }
        match operation {
            LegacyWin64Import::InitializeCriticalSection
            | LegacyWin64Import::InitializeCriticalSectionAndSpinCount => {
                if unicorn
                    .get_data()
                    .windows_critical_sections
                    .contains_key(&address)
                {
                    return Err(format!(
                        "Windows critical section {address:#x} is already initialized"
                    ));
                }
                if unicorn.get_data().windows_critical_sections.len()
                    >= MAX_WINDOWS_CRITICAL_SECTIONS
                {
                    // Capture bounded guest-only evidence before stopping. Reading
                    // the return slot is best effort and cannot replace the error.
                    let caller = unicorn
                        .reg_read(RegisterX86::RSP)
                        .ok()
                        .and_then(|rsp| read_vcomp_u64(unicorn, rsp).ok());
                    let mut held = unicorn
                        .get_data()
                        .windows_critical_sections
                        .iter()
                        .map(|(address, depth)| (*address, *depth))
                        .collect::<Vec<_>>();
                    held.sort_unstable();
                    held.truncate(256);
                    return Err(format!(
                        "Windows critical-section count exceeds {MAX_WINDOWS_CRITICAL_SECTIONS}; requested={address:#x}; caller={caller:x?}; live_sample={held:x?}"
                    ));
                }
                unicorn
                    .mem_write(address, &[0; WINDOWS_CRITICAL_SECTION_BYTES])
                    .map_err(|error| {
                        format!(
                            "Windows critical-section object {address:#x} is not writable: {error}"
                        )
                    })?;
                unicorn
                    .get_data_mut()
                    .windows_critical_sections
                    .insert(address, 0);
                Ok(u64::from(matches!(
                    operation,
                    LegacyWin64Import::InitializeCriticalSectionAndSpinCount
                )))
            }
            LegacyWin64Import::InitializeCriticalSectionEx => {
                const CRITICAL_SECTION_NO_DEBUG_INFO: u32 = 0x0100_0000;
                const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
                let _spin_count = read_win64_import_argument(unicorn, 1)? as u32;
                let flags = read_win64_import_argument(unicorn, 2)? as u32;
                let fail = |unicorn: &mut Unicorn<'_, GuestState>, error: u32| {
                    unicorn.get_data_mut().windows_last_error = error;
                    Ok(0)
                };
                if flags & !CRITICAL_SECTION_NO_DEBUG_INFO != 0 {
                    return fail(unicorn, ERROR_INVALID_PARAMETER);
                }
                if unicorn
                    .get_data()
                    .windows_critical_sections
                    .contains_key(&address)
                {
                    return fail(unicorn, ERROR_INVALID_PARAMETER);
                }
                if unicorn.get_data().windows_critical_sections.len()
                    >= MAX_WINDOWS_CRITICAL_SECTIONS
                {
                    return fail(unicorn, ERROR_NOT_ENOUGH_MEMORY);
                }
                if !guest_range_has_permission(
                    unicorn,
                    address,
                    WINDOWS_CRITICAL_SECTION_BYTES as u64,
                    Prot::WRITE,
                )
                .unwrap_or(false)
                {
                    return fail(unicorn, ERROR_INVALID_PARAMETER);
                }
                if unicorn
                    .mem_write(address, &[0; WINDOWS_CRITICAL_SECTION_BYTES])
                    .is_err()
                {
                    return fail(unicorn, ERROR_INVALID_PARAMETER);
                }
                unicorn
                    .get_data_mut()
                    .windows_critical_sections
                    .insert(address, 0);
                Ok(1)
            }
            LegacyWin64Import::EnterCriticalSection => {
                let lock_count = unicorn
                    .get_data_mut()
                    .windows_critical_sections
                    .get_mut(&address)
                    .ok_or_else(|| {
                        format!("Windows critical section {address:#x} is not initialized")
                    })?;
                *lock_count = lock_count
                    .checked_add(1)
                    .ok_or_else(|| "Windows critical-section recursion overflow".to_string())?;
                if *lock_count > MAX_WINDOWS_CRITICAL_SECTION_RECURSION {
                    *lock_count -= 1;
                    return Err(format!(
                        "Windows critical-section recursion exceeds {MAX_WINDOWS_CRITICAL_SECTION_RECURSION}"
                    ));
                }
                Ok(0)
            }
            LegacyWin64Import::LeaveCriticalSection => {
                let lock_count = unicorn
                    .get_data_mut()
                    .windows_critical_sections
                    .get_mut(&address)
                    .ok_or_else(|| {
                        format!("Windows critical section {address:#x} is not initialized")
                    })?;
                if *lock_count == 0 {
                    return Err(format!(
                        "Windows critical section {address:#x} has an unbalanced leave"
                    ));
                }
                *lock_count -= 1;
                Ok(0)
            }
            LegacyWin64Import::DeleteCriticalSection => {
                let lock_count = unicorn
                    .get_data()
                    .windows_critical_sections
                    .get(&address)
                    .copied()
                    .ok_or_else(|| {
                        format!("Windows critical section {address:#x} is not initialized")
                    })?;
                if lock_count != 0 {
                    return Err(format!(
                        "Windows critical section {address:#x} is still locked {lock_count} times"
                    ));
                }
                unicorn
                    .get_data_mut()
                    .windows_critical_sections
                    .remove(&address);
                Ok(0)
            }
            _ => Err("invalid Windows critical-section operation".into()),
        }
    })();
    match result {
        Ok(returned) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, returned);
        }
        Err(error) => {
            if unicorn.get_data().callback_error.is_none() {
                unicorn.get_data_mut().callback_error = Some(error);
            }
            let _ = unicorn.emu_stop();
        }
    }
}

pub(super) fn emulate_windows_srw_lock(
    unicorn: &mut Unicorn<'_, GuestState>,
    operation: LegacyWin64Import,
) {
    let result = (|| -> Result<(), String> {
        let address = read_win64_import_argument(unicorn, 0)?;
        if address == 0
            || !guest_range_has_permission(unicorn, address, 8, Prot::READ | Prot::WRITE)
                .unwrap_or(false)
        {
            return Err(format!(
                "SRW lock storage {address:#x} is not readable and writable"
            ));
        }
        if operation == LegacyWin64Import::InitializeSrwLock {
            if unicorn
                .get_data()
                .windows_srw_locks
                .get(&address)
                .is_some_and(|lock| lock.owner.is_some() || !lock.waiters.is_empty())
            {
                return Err(format!("cannot initialize active SRW lock {address:#x}"));
            }
            unicorn
                .mem_write(address, &[0; 8])
                .map_err(|error| format!("initialize SRW storage failed: {error}"))?;
            // A zero-initialized lock is registered lazily on first acquire,
            // just like SRWLOCK_INIT; initialization needs no host allocation.
            unicorn.get_data_mut().windows_srw_locks.remove(&address);
            return Ok(());
        }
        if !unicorn.get_data().windows_srw_locks.contains_key(&address) {
            if unicorn.get_data().windows_srw_locks.len() >= MAX_WINDOWS_SRW_LOCKS {
                return Err(format!("SRW lock count exceeds {MAX_WINDOWS_SRW_LOCKS}"));
            }
            let bytes = unicorn
                .mem_read_as_vec(address, 8)
                .map_err(|error| format!("read SRW lock storage failed: {error}"))?;
            if bytes != [0; 8] {
                return Err(format!("SRW lock {address:#x} is not initialized by zero"));
            }
            unicorn
                .get_data_mut()
                .windows_srw_locks
                .insert(address, WindowsSrwLock::default());
        }
        let thread_id = unicorn.get_data().current_windows_thread_id;
        match operation {
            LegacyWin64Import::AcquireSrwLockExclusive => {
                let lock = unicorn
                    .get_data_mut()
                    .windows_srw_locks
                    .get_mut(&address)
                    .expect("SRW lock was inserted");
                if lock.owner.is_none() {
                    lock.owner = Some(thread_id);
                    unicorn
                        .mem_write(address, &1u64.to_le_bytes())
                        .map_err(|error| format!("write acquired SRW state failed: {error}"))?;
                    return Ok(());
                }
                if lock.owner == Some(thread_id) {
                    return Err(format!("SRW lock {address:#x} recursive exclusive acquire"));
                }
                if lock.waiters.len() >= MAX_WINDOWS_SRW_WAITERS {
                    return Err(format!(
                        "SRW lock waiter count exceeds {MAX_WINDOWS_SRW_WAITERS}"
                    ));
                }
                if lock.waiters.contains(&thread_id) {
                    return Err(format!(
                        "thread {thread_id} is already waiting on SRW lock {address:#x}"
                    ));
                }
                lock.waiters.push_back(thread_id);
                let rsp = unicorn
                    .reg_read(RegisterX86::RSP)
                    .map_err(|error| format!("read SRW acquire stack failed: {error}"))?;
                let return_address = read_vcomp_u64(unicorn, rsp)?;
                unicorn
                    .reg_write(RegisterX86::RSP, rsp + 8)
                    .map_err(|error| format!("advance SRW acquire stack failed: {error}"))?;
                unicorn
                    .reg_write(RegisterX86::RIP, return_address)
                    .map_err(|error| format!("advance SRW acquire return failed: {error}"))?;
                unicorn.get_data_mut().scheduler_yield_reason = Some(SchedulerYieldReason::SrwLock);
                unicorn.get_data_mut().scheduler_resume_rip = return_address;
                unicorn
                    .emu_stop()
                    .map_err(|error| format!("SRW acquire scheduler stop failed: {error}"))
            }
            LegacyWin64Import::TryAcquireSrwLockExclusive => {
                let lock = unicorn
                    .get_data_mut()
                    .windows_srw_locks
                    .get_mut(&address)
                    .expect("SRW lock was inserted");
                let acquired = lock.owner.is_none();
                if acquired {
                    lock.owner = Some(thread_id);
                    unicorn
                        .mem_write(address, &1u64.to_le_bytes())
                        .map_err(|error| format!("write acquired SRW state failed: {error}"))?;
                }
                unicorn
                    .reg_write(RegisterX86::RAX, u64::from(acquired))
                    .map_err(|error| format!("write SRW try-acquire result failed: {error}"))
            }
            LegacyWin64Import::ReleaseSrwLockExclusive => {
                let lock = unicorn
                    .get_data_mut()
                    .windows_srw_locks
                    .get_mut(&address)
                    .expect("SRW lock was inserted");
                if lock.owner != Some(thread_id) {
                    return Err(format!(
                        "thread {thread_id} does not own SRW lock {address:#x}"
                    ));
                }
                let next = lock.waiters.pop_front();
                lock.owner = next;
                unicorn
                    .mem_write(address, &(u64::from(next.is_some())).to_le_bytes())
                    .map_err(|error| format!("write released SRW state failed: {error}"))?;
                if let Some(waiter) = next.filter(|waiter| *waiter != 1) {
                    unicorn
                        .get_data_mut()
                        .scheduler_woken_threads
                        .push_back(waiter);
                    unicorn.get_data_mut().scheduler_ready_hint = true;
                }
                Ok(())
            }
            _ => Err("invalid SRW lock operation".into()),
        }
    })();
    if let Err(error) = result {
        if unicorn.get_data().callback_error.is_none() {
            unicorn.get_data_mut().callback_error = Some(error);
        }
        let _ = unicorn.emu_stop();
    }
}

pub(in crate::x64) fn install_windows_condition_variable_callbacks(
    unicorn: &mut Unicorn<'static, GuestState>,
) -> Result<(), GuestError> {
    for address in [
        HOST_INITIALIZE_CONDITION_VARIABLE,
        HOST_SLEEP_CONDITION_VARIABLE_CS,
        HOST_WAKE_CONDITION_VARIABLE,
        HOST_WAKE_ALL_CONDITION_VARIABLE,
    ] {
        uc(
            "write condition-variable callback return",
            unicorn.mem_write(address, &[0xc3]),
        )?;
    }
    uc(
        "install InitializeConditionVariable callback",
        unicorn.add_code_hook(
            HOST_INITIALIZE_CONDITION_VARIABLE,
            HOST_INITIALIZE_CONDITION_VARIABLE,
            |unicorn, _, _| emulate_windows_condition_variable(unicorn, 0),
        ),
    )?;
    uc(
        "install SleepConditionVariableCS callback",
        unicorn.add_code_hook(
            HOST_SLEEP_CONDITION_VARIABLE_CS,
            HOST_SLEEP_CONDITION_VARIABLE_CS,
            |unicorn, _, _| emulate_windows_condition_variable(unicorn, 1),
        ),
    )?;
    uc(
        "install WakeConditionVariable callback",
        unicorn.add_code_hook(
            HOST_WAKE_CONDITION_VARIABLE,
            HOST_WAKE_CONDITION_VARIABLE,
            |unicorn, _, _| emulate_windows_condition_variable(unicorn, 2),
        ),
    )?;
    uc(
        "install WakeAllConditionVariable callback",
        unicorn.add_code_hook(
            HOST_WAKE_ALL_CONDITION_VARIABLE,
            HOST_WAKE_ALL_CONDITION_VARIABLE,
            |unicorn, _, _| emulate_windows_condition_variable(unicorn, 3),
        ),
    )?;
    Ok(())
}

pub(in crate::x64) fn install_dynamic_windows_import_callbacks(
    unicorn: &mut Unicorn<'static, GuestState>,
) -> Result<(), GuestError> {
    uc(
        "write dynamic FlsAlloc callback return",
        unicorn.mem_write(HOST_DYNAMIC_FLS_ALLOC, &[0xc3]),
    )?;
    uc(
        "install dynamic FlsAlloc callback",
        unicorn.add_code_hook(
            HOST_DYNAMIC_FLS_ALLOC,
            HOST_DYNAMIC_FLS_ALLOC,
            |unicorn, _, _| {
                emulate_fls(unicorn, LegacyWin64Import::FlsAlloc);
            },
        ),
    )?;
    Ok(())
}

fn emulate_windows_condition_variable(unicorn: &mut Unicorn<'_, GuestState>, operation: u8) {
    let result = (|| -> Result<(), String> {
        let address = read_win64_import_argument(unicorn, 0)?;
        if address == 0 {
            return Err("Windows condition-variable pointer is null".into());
        }
        match operation {
            0 => {
                if unicorn
                    .get_data()
                    .windows_condition_variables
                    .contains(&address)
                {
                    return Err(format!(
                        "Windows condition variable {address:#x} is already initialized"
                    ));
                }
                if unicorn.get_data().windows_condition_variables.len()
                    >= MAX_WINDOWS_CONDITION_VARIABLES
                {
                    return Err(format!(
                        "Windows condition-variable count exceeds {MAX_WINDOWS_CONDITION_VARIABLES}"
                    ));
                }
                unicorn.mem_write(address, &[0; 8]).map_err(|error| {
                    format!("Windows condition variable {address:#x} is not writable: {error}")
                })?;
                unicorn
                    .get_data_mut()
                    .windows_condition_variables
                    .insert(address);
                let _ = unicorn.reg_write(RegisterX86::RAX, 0);
                Ok(())
            }
            1 => {
                ensure_windows_condition_variable(unicorn, address)?;
                Err("blocking SleepConditionVariableCS is unsupported in the serial backend".into())
            }
            2 | 3 => {
                ensure_windows_condition_variable(unicorn, address)?;
                let _ = unicorn.reg_write(RegisterX86::RAX, 0);
                Ok(())
            }
            _ => Err("invalid Windows condition-variable operation".into()),
        }
    })();
    if let Err(error) = result {
        if unicorn.get_data().callback_error.is_none() {
            unicorn.get_data_mut().callback_error = Some(error);
        }
        let _ = unicorn.emu_stop();
    }
}

pub(in crate::x64) fn record_windows_address_waiter(
    state: &mut GuestState,
    address: u64,
    thread_id: u32,
) -> Result<(), String> {
    if address == 0 {
        return Err("WaitOnAddress address is null".into());
    }
    if !state.windows_address_waiters.contains_key(&address)
        && state.windows_address_waiters.len() >= MAX_WINDOWS_ADDRESS_WAIT_LOCATIONS
    {
        return Err(format!(
            "Windows address-wait location count exceeds {MAX_WINDOWS_ADDRESS_WAIT_LOCATIONS}"
        ));
    }
    let waiters = state.windows_address_waiters.entry(address).or_default();
    if !waiters.contains(&thread_id) && waiters.len() >= MAX_WINDOWS_ADDRESS_WAITERS_PER_LOCATION {
        return Err(format!(
            "Windows address waiter count at {address:#x} exceeds \
             {MAX_WINDOWS_ADDRESS_WAITERS_PER_LOCATION}"
        ));
    }
    waiters.insert(thread_id);
    Ok(())
}

pub(super) fn emulate_wake_by_address_all(unicorn: &mut Unicorn<'_, GuestState>) {
    // Windows treats the argument as an address identity for waking purposes;
    // WakeByAddressAll neither returns a status nor needs to read the pointed-to
    // bytes.  This makes NULL, stale, and unmapped no-waiter addresses safe
    // no-ops and avoids leaking host synchronization or memory behavior.
    emulate_wake_by_address(unicorn, true);
}

pub(super) fn emulate_wake_by_address(unicorn: &mut Unicorn<'_, GuestState>, wake_all: bool) {
    let address = unicorn.reg_read(RegisterX86::RCX).unwrap_or_default();
    let state = unicorn.get_data_mut();
    let valid = state.windows_address_waiters.len() <= MAX_WINDOWS_ADDRESS_WAIT_LOCATIONS
        && state
            .windows_address_waiters
            .values()
            .all(|waiters| waiters.len() <= MAX_WINDOWS_ADDRESS_WAITERS_PER_LOCATION);
    if !valid {
        if state.callback_error.is_none() {
            state.callback_error = Some("Windows address-wait state exceeded its bounds".into());
        }
        let _ = unicorn.emu_stop();
        return;
    }
    let mut awakened = Vec::new();
    if wake_all {
        if let Some(waiters) = state.windows_address_waiters.remove(&address) {
            awakened.extend(waiters);
        }
    } else if let Some(waiters) = state.windows_address_waiters.get_mut(&address) {
        if let Some(thread_id) = waiters.first().copied() {
            waiters.remove(&thread_id);
            awakened.push(thread_id);
        }
        if waiters.is_empty() {
            state.windows_address_waiters.remove(&address);
        }
    }
    for thread_id in awakened {
        if thread_id == 1 {
            if let Some(main_wait) = state.scheduler_main_wait.as_mut() {
                if main_wait.address == address {
                    main_wait.woken = true;
                }
            }
            continue;
        }
        if !state
            .windows_threads
            .values()
            .any(|thread| thread.id == thread_id && !thread.completed)
        {
            continue;
        }
        if state.scheduler_woken_threads.len() >= MAX_WINDOWS_THREADS {
            if state.callback_error.is_none() {
                state.callback_error = Some(format!(
                    "Windows address wake queue exceeds {MAX_WINDOWS_THREADS} threads"
                ));
            }
            let _ = unicorn.emu_stop();
            return;
        }
        state.scheduler_woken_threads.push_back(thread_id);
        state.scheduler_ready_hint = true;
    }
}

pub(super) fn emulate_wait_on_address(unicorn: &mut Unicorn<'_, GuestState>) {
    const ERROR_TIMEOUT: u32 = 1460;
    let result = (|| -> Result<(), String> {
        let address = read_win64_import_argument(unicorn, 0)?;
        let compare_address = read_win64_import_argument(unicorn, 1)?;
        let address_size = read_win64_import_argument(unicorn, 2)?;
        let milliseconds = read_win64_import_argument(unicorn, 3)? as u32;
        let size = match address_size {
            1 | 2 | 4 | 8 => address_size as usize,
            _ => {
                unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
                unicorn.reg_write(RegisterX86::RAX, 0).map_err(|error| {
                    format!("WaitOnAddress invalid-size return failed: {error}")
                })?;
                return Ok(());
            }
        };
        if address == 0 || compare_address == 0 {
            unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
            unicorn
                .reg_write(RegisterX86::RAX, 0)
                .map_err(|error| format!("WaitOnAddress null return failed: {error}"))?;
            return Ok(());
        }
        let mut current = [0_u8; 8];
        let mut compare = [0_u8; 8];
        if unicorn.mem_read(address, &mut current[..size]).is_err()
            || unicorn
                .mem_read(compare_address, &mut compare[..size])
                .is_err()
        {
            unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
            unicorn
                .reg_write(RegisterX86::RAX, 0)
                .map_err(|error| format!("WaitOnAddress pointer return failed: {error}"))?;
            return Ok(());
        }
        if current[..size] != compare[..size] {
            unicorn
                .reg_write(RegisterX86::RAX, 1)
                .map_err(|error| format!("WaitOnAddress changed return failed: {error}"))?;
            return Ok(());
        }
        if milliseconds == 0 {
            unicorn.get_data_mut().windows_last_error = ERROR_TIMEOUT;
            unicorn
                .reg_write(RegisterX86::RAX, 0)
                .map_err(|error| format!("WaitOnAddress timeout return failed: {error}"))?;
            return Ok(());
        }
        if milliseconds != u32::MAX && unicorn.get_data().scheduler_switches_remaining <= 1 {
            unicorn.get_data_mut().windows_last_error = ERROR_TIMEOUT;
            unicorn.reg_write(RegisterX86::RAX, 0).map_err(|error| {
                format!("WaitOnAddress exhausted-scheduler timeout return failed: {error}")
            })?;
            return Ok(());
        }
        let thread_id = unicorn.get_data().current_windows_thread_id;
        record_windows_address_waiter(unicorn.get_data_mut(), address, thread_id)?;
        let rsp = unicorn
            .reg_read(RegisterX86::RSP)
            .map_err(|error| format!("WaitOnAddress stack read failed: {error}"))?;
        let return_address = read_vcomp_u64(unicorn, rsp)?;
        unicorn
            .reg_write(RegisterX86::RSP, rsp + 8)
            .map_err(|error| format!("WaitOnAddress stack advance failed: {error}"))?;
        unicorn
            .reg_write(RegisterX86::RIP, return_address)
            .map_err(|error| format!("WaitOnAddress return target failed: {error}"))?;
        // A resumed wait may be spurious; Win32 callers must re-check their
        // predicate.  TRUE means only that this bounded wait attempt returned.
        unicorn
            .reg_write(RegisterX86::RAX, 1)
            .map_err(|error| format!("WaitOnAddress wake return failed: {error}"))?;
        unicorn.get_data_mut().scheduler_yield_reason = Some(SchedulerYieldReason::AddressWait);
        unicorn.get_data_mut().scheduler_resume_rip = return_address;
        let deadline = (milliseconds != u32::MAX).then(|| {
            let bounded_ticks = u64::from(milliseconds).min(
                unicorn
                    .get_data()
                    .scheduler_switches_remaining
                    .saturating_sub(1),
            );
            unicorn
                .get_data()
                .scheduler_virtual_tick
                .saturating_add(bounded_ticks)
        });
        if unicorn.get_data().pending_windows_thread.is_some() {
            unicorn.get_data_mut().scheduler_wait_deadline = deadline;
        } else {
            unicorn.get_data_mut().scheduler_main_wait = Some(SchedulerMainWait {
                address,
                deadline,
                woken: false,
            });
        }
        unicorn
            .emu_stop()
            .map_err(|error| format!("WaitOnAddress scheduler stop failed: {error}"))
    })();
    if let Err(error) = result {
        if unicorn.get_data().callback_error.is_none() {
            unicorn.get_data_mut().callback_error = Some(error);
        }
        let _ = unicorn.emu_stop();
    }
}

fn ensure_windows_condition_variable(
    unicorn: &mut Unicorn<'_, GuestState>,
    address: u64,
) -> Result<(), String> {
    if unicorn
        .get_data()
        .windows_condition_variables
        .contains(&address)
    {
        return Ok(());
    }
    if unicorn.get_data().windows_condition_variables.len() >= MAX_WINDOWS_CONDITION_VARIABLES {
        return Err(format!(
            "Windows condition-variable count exceeds {MAX_WINDOWS_CONDITION_VARIABLES}"
        ));
    }
    let bytes = unicorn.mem_read_as_vec(address, 8).map_err(|error| {
        format!("Windows condition variable {address:#x} is unreadable: {error}")
    })?;
    if bytes != [0; 8] {
        return Err(format!(
            "Windows condition variable {address:#x} is neither initialized nor zero-initialized"
        ));
    }
    // CONDITION_VARIABLE_INIT is all-zero and is a complete supported
    // initialization path on Windows.  Writing the same bytes validates that
    // the guest object is writable before retaining it as live state.
    unicorn.mem_write(address, &[0; 8]).map_err(|error| {
        format!("Windows condition variable {address:#x} is not writable: {error}")
    })?;
    unicorn
        .get_data_mut()
        .windows_condition_variables
        .insert(address);
    Ok(())
}

pub(super) fn emulate_windows_condition_variable_srw(
    unicorn: &mut Unicorn<'_, GuestState>,
    operation: LegacyWin64Import,
) {
    let result = (|| -> Result<u64, String> {
        let condition = read_win64_import_argument(unicorn, 0)?;
        ensure_windows_condition_variable(unicorn, condition)?;
        match operation {
            LegacyWin64Import::InitializeConditionVariable => Ok(0),
            LegacyWin64Import::WakeConditionVariable
            | LegacyWin64Import::WakeAllConditionVariable => {
                let wake_all = operation == LegacyWin64Import::WakeAllConditionVariable;
                let waiters = unicorn
                    .get_data_mut()
                    .windows_condition_waiters
                    .entry(condition)
                    .or_default();
                let selected = if wake_all {
                    waiters.drain(..).collect::<Vec<_>>()
                } else {
                    waiters.pop_front().into_iter().collect()
                };
                for thread_id in selected {
                    if !unicorn
                        .get_data()
                        .scheduler_woken_threads
                        .contains(&thread_id)
                    {
                        unicorn
                            .get_data_mut()
                            .scheduler_woken_threads
                            .push_back(thread_id);
                    }
                }
                Ok(0)
            }
            LegacyWin64Import::SleepConditionVariableSrw => {
                let lock_address = read_win64_import_argument(unicorn, 1)?;
                let timeout = read_win64_import_argument(unicorn, 2)? as u32;
                let flags = read_win64_import_argument(unicorn, 3)? as u32;
                if flags != 0 {
                    return Err("shared SleepConditionVariableSRW is unsupported".into());
                }
                let thread_id = unicorn.get_data().current_windows_thread_id;
                let lock = unicorn
                    .get_data_mut()
                    .windows_srw_locks
                    .get_mut(&lock_address)
                    .ok_or_else(|| {
                        format!("condition variable uses unknown SRW lock {lock_address:#x}")
                    })?;
                if lock.owner != Some(thread_id) {
                    return Err(format!(
                        "thread {thread_id} does not own condition-variable SRW lock"
                    ));
                }
                let next = lock.waiters.pop_front();
                lock.owner = next;
                unicorn
                    .mem_write(lock_address, &(u64::from(next.is_some())).to_le_bytes())
                    .map_err(|error| format!("condition variable SRW release failed: {error}"))?;
                if let Some(waiter) = next.filter(|waiter| *waiter != 1) {
                    unicorn
                        .get_data_mut()
                        .scheduler_woken_threads
                        .push_back(waiter);
                }
                if timeout == 0 {
                    unicorn.get_data_mut().windows_last_error = 1460;
                    return Ok(0);
                }
                if unicorn.get_data().pending_windows_thread.is_none() {
                    return Err("main-thread SleepConditionVariableSRW is unsupported".into());
                }
                let waiters = unicorn
                    .get_data_mut()
                    .windows_condition_waiters
                    .entry(condition)
                    .or_default();
                if waiters.len() >= 1024 || waiters.contains(&thread_id) {
                    return Err("condition-variable waiter capacity or duplication".into());
                }
                waiters.push_back(thread_id);
                unicorn
                    .get_data_mut()
                    .scheduler_condition_locks
                    .insert(thread_id, lock_address);
                let rsp = unicorn
                    .reg_read(RegisterX86::RSP)
                    .map_err(|e| e.to_string())?;
                let return_address = read_vcomp_u64(unicorn, rsp)?;
                unicorn
                    .reg_write(RegisterX86::RSP, rsp + 8)
                    .map_err(|e| e.to_string())?;
                unicorn
                    .reg_write(RegisterX86::RIP, return_address)
                    .map_err(|e| e.to_string())?;
                unicorn
                    .reg_write(RegisterX86::RAX, 1)
                    .map_err(|e| e.to_string())?;
                unicorn.get_data_mut().scheduler_yield_reason =
                    Some(SchedulerYieldReason::ConditionVariable);
                unicorn.get_data_mut().scheduler_resume_rip = return_address;
                unicorn.get_data_mut().scheduler_wait_deadline = (timeout != u32::MAX)
                    .then(|| unicorn.get_data().scheduler_virtual_tick + u64::from(timeout));
                unicorn.emu_stop().map_err(|e| e.to_string())?;
                Ok(1)
            }
            _ => Err("invalid condition-variable operation".into()),
        }
    })();
    finish_guest_stdio(unicorn, result);
}

fn set_fls_error(unicorn: &mut Unicorn<'_, GuestState>, error: String, returned: u64) {
    if unicorn.get_data().callback_error.is_none() {
        unicorn.get_data_mut().callback_error = Some(error);
    }
    let _ = unicorn.reg_write(RegisterX86::RAX, returned);
}

pub(in crate::x64) fn emulate_tls(
    unicorn: &mut Unicorn<'_, GuestState>,
    operation: LegacyWin64Import,
) {
    const TLS_OUT_OF_INDEXES: u64 = u32::MAX as u64;
    const ERROR_SUCCESS: u32 = 0;
    const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
    let returned = match operation {
        LegacyWin64Import::TlsAlloc => {
            if let Some(index) = (0..MAX_WINDOWS_TLS_SLOTS)
                .find(|index| !unicorn.get_data().windows_tls_slots.contains_key(index))
            {
                unicorn.get_data_mut().windows_tls_slots.insert(index, 0);
                u64::from(index)
            } else {
                unicorn.get_data_mut().windows_last_error = ERROR_NOT_ENOUGH_MEMORY;
                TLS_OUT_OF_INDEXES
            }
        }
        LegacyWin64Import::TlsGetValue => {
            let index = read_win64_import_argument(unicorn, 0).unwrap_or(u64::MAX) as u32;
            if let Some(value) = unicorn.get_data().windows_tls_slots.get(&index).copied() {
                unicorn.get_data_mut().windows_last_error = ERROR_SUCCESS;
                value
            } else {
                unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
                0
            }
        }
        LegacyWin64Import::TlsSetValue => {
            let index = read_win64_import_argument(unicorn, 0).unwrap_or(u64::MAX) as u32;
            let value = read_win64_import_argument(unicorn, 1).unwrap_or_default();
            if let Some(slot) = unicorn.get_data_mut().windows_tls_slots.get_mut(&index) {
                *slot = value;
                1
            } else {
                unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
                0
            }
        }
        LegacyWin64Import::TlsFree => {
            let index = read_win64_import_argument(unicorn, 0).unwrap_or(u64::MAX) as u32;
            if unicorn
                .get_data_mut()
                .windows_tls_slots
                .remove(&index)
                .is_some()
            {
                1
            } else {
                unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
                0
            }
        }
        _ => 0,
    };
    let _ = unicorn.reg_write(RegisterX86::RAX, returned);
}

fn fls_index_argument(unicorn: &mut Unicorn<'_, GuestState>) -> Result<u32, String> {
    Ok(read_win64_import_argument(unicorn, 0)? as u32)
}

pub(in crate::x64) fn emulate_fls(
    unicorn: &mut Unicorn<'_, GuestState>,
    operation: LegacyWin64Import,
) {
    let result = (|| -> Result<u64, String> {
        match operation {
            LegacyWin64Import::FlsAlloc => {
                let callback = read_win64_import_argument(unicorn, 0)?;
                if callback != 0 && !image_executable_address(unicorn.get_data(), callback) {
                    return Err(format!(
                        "FlsAlloc callback {callback:#x} is outside the executable image"
                    ));
                }
                let index = (0..MAX_WINDOWS_FLS_SLOTS)
                    .find(|index| !unicorn.get_data().windows_fls_slots.contains_key(index))
                    .ok_or_else(|| format!("FLS slot count exceeds {MAX_WINDOWS_FLS_SLOTS}"))?;
                unicorn
                    .get_data_mut()
                    .windows_fls_slots
                    .insert(index, WindowsFlsSlot { callback, value: 0 });
                Ok(u64::from(index))
            }
            LegacyWin64Import::FlsGetValue => {
                let index = fls_index_argument(unicorn)?;
                unicorn
                    .get_data()
                    .windows_fls_slots
                    .get(&index)
                    .map(|slot| slot.value)
                    .ok_or_else(|| format!("FlsGetValue index {index} is not allocated"))
            }
            LegacyWin64Import::FlsSetValue => {
                let index = fls_index_argument(unicorn)?;
                let value = read_win64_import_argument(unicorn, 1)?;
                let slot = unicorn
                    .get_data_mut()
                    .windows_fls_slots
                    .get_mut(&index)
                    .ok_or_else(|| format!("FlsSetValue index {index} is not allocated"))?;
                slot.value = value;
                Ok(1)
            }
            _ => Err("invalid FLS operation".into()),
        }
    })();
    match result {
        Ok(returned) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, returned);
        }
        Err(error) => {
            let returned = if operation == LegacyWin64Import::FlsAlloc {
                u64::from(u32::MAX)
            } else {
                0
            };
            set_fls_error(unicorn, error, returned);
        }
    }
}

fn finish_fls_free(
    unicorn: &mut Unicorn<'_, GuestState>,
    pending: PendingFlsFree,
) -> Result<(), String> {
    if unicorn
        .get_data_mut()
        .windows_fls_slots
        .remove(&pending.index)
        .is_none()
    {
        return Err(format!(
            "FlsFree index {} disappeared during callback",
            pending.index
        ));
    }
    unicorn
        .reg_write(RegisterX86::RSP, pending.continuation_rsp)
        .map_err(|error| format!("FlsFree final stack write failed: {error}"))?;
    unicorn
        .reg_write(RegisterX86::R11, pending.return_address)
        .map_err(|error| format!("FlsFree return target write failed: {error}"))?;
    unicorn
        .reg_write(RegisterX86::RAX, 1)
        .map_err(|error| format!("FlsFree return value write failed: {error}"))
}

fn fail_fls_free(unicorn: &mut Unicorn<'_, GuestState>, error: String) {
    unicorn.get_data_mut().pending_fls_free = None;
    set_fls_error(unicorn, error, 0);
    let _ = unicorn.emu_stop();
}

pub(super) fn emulate_fls_free(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<(), String> {
        if unicorn.get_data().pending_fls_free.is_some() {
            return Err("nested FlsFree callback is unsupported".into());
        }
        let index = fls_index_argument(unicorn)?;
        let slot = unicorn
            .get_data()
            .windows_fls_slots
            .get(&index)
            .copied()
            .ok_or_else(|| format!("FlsFree index {index} is not allocated"))?;
        let rsp = unicorn
            .reg_read(RegisterX86::RSP)
            .map_err(|error| format!("FlsFree stack read failed: {error}"))?;
        let return_address = read_vcomp_u64(unicorn, rsp)
            .map_err(|error| format!("FlsFree return address read failed: {error}"))?;
        if return_address != RETURN_ADDRESS
            && !image_executable_address(unicorn.get_data(), return_address)
        {
            return Err(format!(
                "FlsFree caller return {return_address:#x} is outside the executable image"
            ));
        }
        let continuation_rsp = rsp
            .checked_add(8)
            .ok_or_else(|| "FlsFree continuation stack overflow".to_string())?;
        let pending = PendingFlsFree {
            index,
            return_address,
            continuation_rsp,
        };
        if slot.callback == 0 || slot.value == 0 {
            return finish_fls_free(unicorn, pending);
        }
        unicorn
            .mem_write(rsp, &HOST_FLS_FREE_CONTINUE.to_le_bytes())
            .map_err(|error| format!("FlsFree callback continuation write failed: {error}"))?;
        unicorn
            .reg_write(RegisterX86::RCX, slot.value)
            .map_err(|error| format!("FlsFree callback argument write failed: {error}"))?;
        unicorn
            .reg_write(RegisterX86::R11, slot.callback)
            .map_err(|error| format!("FlsFree callback target write failed: {error}"))?;
        unicorn.get_data_mut().pending_fls_free = Some(pending);
        Ok(())
    })();
    if let Err(error) = result {
        fail_fls_free(unicorn, error);
    }
}

pub(in crate::x64) fn continue_fls_free(unicorn: &mut Unicorn<'_, GuestState>, _: u64, _: u32) {
    let result = (|| -> Result<(), String> {
        let rsp = unicorn
            .reg_read(RegisterX86::RSP)
            .map_err(|error| format!("FlsFree callback stack read failed: {error}"))?;
        let pending = unicorn
            .get_data_mut()
            .pending_fls_free
            .take()
            .ok_or_else(|| "FlsFree continuation has no pending callback".to_string())?;
        if rsp != pending.continuation_rsp {
            return Err(format!(
                "FlsFree callback stack {rsp:#x} does not match {:#x}",
                pending.continuation_rsp
            ));
        }
        finish_fls_free(unicorn, pending)
    })();
    if let Err(error) = result {
        fail_fls_free(unicorn, error);
    }
}

pub(in crate::x64) fn emulate_initialize_slist_head(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = read_win64_import_argument(unicorn, 0).and_then(|output| {
        if output == 0 {
            return Err("InitializeSListHead output pointer is null".to_string());
        }
        unicorn.mem_write(output, &[0; 16]).map_err(|error| {
            format!("InitializeSListHead output {output:#x} is not writable: {error}")
        })
    });
    if let Err(error) = result {
        unicorn.get_data_mut().callback_error = Some(error);
    }
}
