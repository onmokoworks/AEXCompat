//! Guest COM apartment lifecycle, security defaults, and activation failures.

use super::helpers::{guest_range_has_permission, read_win64_import_argument};
use crate::x64::types::GuestState;
use crate::x64::{Prot, Unicorn};

// Guest apartment state only. COM activation, marshaling and RPC remain
// unsupported until their interfaces are implemented; no host COM is invoked.
pub(super) fn guest_com_lifecycle(
    unicorn: &mut Unicorn<'_, GuestState>,
    initialize: bool,
) -> Result<u64, String> {
    let thread = unicorn.get_data().current_windows_thread_id;
    if !initialize {
        let apartments = &mut unicorn.get_data_mut().com_apartments;
        if let Some((_, count)) = apartments.get_mut(&thread) {
            *count -= 1;
            if *count == 0 {
                apartments.remove(&thread);
            }
        }
        return Ok(0); // void; an unmatched uninitialize has no effect
    }
    let reserved = read_win64_import_argument(unicorn, 0)?;
    let flags = read_win64_import_argument(unicorn, 1)? as u32;
    if reserved != 0 || flags & !0x0e != 0 {
        return Ok(0x80070057);
    }
    let mode = flags & 2; // COINIT_APARTMENTTHREADED; zero is MTA
    let apartments = &mut unicorn.get_data_mut().com_apartments;
    if let Some((current, count)) = apartments.get_mut(&thread) {
        if *current != mode {
            return Ok(0x80010106);
        } // RPC_E_CHANGED_MODE
        if *count >= 1024 {
            return Ok(0x8007000e);
        }
        *count += 1;
        return Ok(1); // S_FALSE still requires balancing CoUninitialize
    }
    if apartments.len() >= 4096 {
        return Ok(0x8007000e);
    }
    apartments.insert(thread, (mode, 1));
    Ok(0)
}

// Store process defaults only: this does not authenticate, impersonate, register
// an RPC endpoint or authorize a call. Activation/marshaling remain explicit
// gaps, and any future transport must implement the recorded security policy.
pub(super) fn guest_com_security(unicorn: &mut Unicorn<'_, GuestState>) -> Result<u64, String> {
    if unicorn.get_data().com_security.is_some() {
        return Ok(0x80010119); // RPC_E_TOO_LATE, process-wide, survives apartment teardown
    }
    let descriptor = read_win64_import_argument(unicorn, 0)?;
    let services = read_win64_import_argument(unicorn, 1)? as u32 as i32;
    let service_list = read_win64_import_argument(unicorn, 2)?;
    let reserved1 = read_win64_import_argument(unicorn, 3)?;
    let authentication = read_win64_import_argument(unicorn, 4)? as u32;
    let impersonation = read_win64_import_argument(unicorn, 5)? as u32;
    let auth_list = read_win64_import_argument(unicorn, 6)?;
    let capabilities = read_win64_import_argument(unicorn, 7)? as u32;
    let reserved3 = read_win64_import_argument(unicorn, 8)?;
    if reserved1 != 0 || reserved3 != 0 {
        return Ok(0x80070057);
    }
    // AppID and IAccessControl flags change interpretation/validation of the
    // other arguments; reject unmodeled capabilities before normal validation.
    if capabilities != 0 || descriptor != 0 || auth_list != 0 {
        return Err("CoInitializeSecurity explicit security descriptors, credentials or capabilities unsupported".to_string());
    }
    if services < -1
        || authentication > 6
        || !(1..=4).contains(&impersonation)
        || (services == -1 && service_list != 0)
    {
        return Ok(0x80070057);
    }
    if services > 0 || service_list != 0 {
        return Err(
            "CoInitializeSecurity explicit authentication service registration unsupported"
                .to_string(),
        );
    }
    unicorn.get_data_mut().com_security = Some((services, authentication, impersonation));
    Ok(0)
}

// The guest application registry is empty and no COM factories or activation
// contexts are installed. This implements local lookup failure, not a COM/WMI
// provider. Registration APIs and remote activation remain explicit gaps.
pub(super) fn guest_com_create_instance(
    unicorn: &mut Unicorn<'_, GuestState>,
) -> Result<u64, String> {
    let class = read_win64_import_argument(unicorn, 0)?;
    let outer = read_win64_import_argument(unicorn, 1)?;
    let context = read_win64_import_argument(unicorn, 2)? as u32;
    let interface = read_win64_import_argument(unicorn, 3)?;
    let output = read_win64_import_argument(unicorn, 4)?;
    if output == 0 {
        return Ok(0x80004003);
    } // E_POINTER
    if !guest_range_has_permission(unicorn, output, 8, Prot::WRITE)? {
        return Err("CoCreateInstance output is not writable".into());
    }
    for (name, address) in [("CLSID", class), ("IID", interface)] {
        if address == 0 || !guest_range_has_permission(unicorn, address, 16, Prot::READ)? {
            return Err(format!("CoCreateInstance {name} is not readable"));
        }
    }
    if outer != 0 || context == 0 || context & !7 != 0 {
        return Err(
            "CoCreateInstance aggregation or nonlocal/extended class context unsupported".into(),
        );
    }
    let state = unicorn.get_data();
    let initialized = state
        .com_apartments
        .contains_key(&state.current_windows_thread_id);
    if !initialized && state.com_apartments.values().any(|(mode, _)| *mode == 0) {
        return Err("CoCreateInstance implicit MTA association unsupported".into());
    }
    let result = if initialized { 0x80040154 } else { 0x800401f0 };
    unicorn
        .mem_write(output, &[0; 8])
        .map_err(|error| format!("CoCreateInstance output: {error}"))?;
    Ok(result)
}
