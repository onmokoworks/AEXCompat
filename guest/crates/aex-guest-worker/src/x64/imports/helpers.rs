//! Shared Win64 argument decoding and guest memory permission checks.

use crate::x64::types::GuestState;
use crate::x64::{Prot, RegisterX86, Unicorn};

pub(in crate::x64) const MAX_WIN64_IMPORT_ARGUMENTS: usize = 12;

pub(in crate::x64) fn guest_range_has_permission(
    unicorn: &Unicorn<'_, GuestState>,
    address: u64,
    length: u64,
    permission: Prot,
) -> Result<bool, String> {
    if length == 0 {
        return Ok(true);
    }
    let Some(end) = address.checked_add(length - 1) else {
        return Ok(false);
    };
    if permission == Prot::READ && unicorn.get_data().sealed_image_contains(address, end) {
        return Ok(true);
    }
    aex_unicorn_buffer::range_has_protection(unicorn, address, length, permission)
        .map_err(|error| format!("guest memory-map query failed: {error}"))
}

pub(in crate::x64) fn read_win64_import_argument(
    unicorn: &Unicorn<'_, GuestState>,
    index: usize,
) -> Result<u64, String> {
    if index >= MAX_WIN64_IMPORT_ARGUMENTS {
        return Err(format!(
            "Win64 import argument {} exceeds the supported 1..={MAX_WIN64_IMPORT_ARGUMENTS} range",
            index + 1
        ));
    }
    let register = match index {
        0 => Some(RegisterX86::RCX),
        1 => Some(RegisterX86::RDX),
        2 => Some(RegisterX86::R8),
        3 => Some(RegisterX86::R9),
        _ => None,
    };
    if let Some(register) = register {
        return unicorn
            .reg_read(register)
            .map_err(|error| format!("read Win64 import argument {}: {error}", index + 1));
    }
    let rsp = unicorn
        .reg_read(RegisterX86::RSP)
        .map_err(|error| format!("read Win64 import stack pointer: {error}"))?;
    let offset = 0x28 + ((index - 4) as u64 * 8);
    let address = rsp
        .checked_add(offset)
        .ok_or_else(|| "Win64 import stack argument address overflow".to_string())?;
    let bytes = unicorn
        .mem_read_as_vec(address, 8)
        .map_err(|error| format!("read Win64 import argument {}: {error}", index + 1))?;
    Ok(u64::from_le_bytes(bytes.try_into().map_err(|_| {
        "Win64 import stack argument returned the wrong size".to_string()
    })?))
}
