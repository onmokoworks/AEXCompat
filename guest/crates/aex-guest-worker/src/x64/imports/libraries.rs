//! Guest DLL handles, reference counts, loading, and dynamic symbol lookup.

use super::helpers::{guest_range_has_permission, read_win64_import_argument};
use super::string_locale::read_strncpy_s_source;
use crate::x64::callbacks::read_crt_stdio_c_string;
use crate::x64::files::finish_guest_stdio;
use crate::x64::libraries::{guest_library_by_name, guest_module_from_address};
use crate::x64::types::GuestState;
use crate::x64::{
    ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_HANDLE, ERROR_INVALID_PARAMETER, ERROR_MOD_NOT_FOUND,
    ERROR_NOT_ENOUGH_MEMORY, ERROR_PROC_NOT_FOUND, HOST_DYNAMIC_FLS_ALLOC,
    HOST_INITIALIZE_CONDITION_VARIABLE, HOST_SLEEP_CONDITION_VARIABLE_CS,
    HOST_WAKE_ALL_CONDITION_VARIABLE, HOST_WAKE_CONDITION_VARIABLE, MAX_WINDOWS_MODULE_REFERENCES,
    Prot, RegisterX86, Unicorn, WINDOWS_KERNEL32_MODULE_TOKEN, WINDOWS_NTDLL_MODULE_TOKEN,
};

fn retain_windows_module_reference(unicorn: &mut Unicorn<'_, GuestState>, module: u64) -> bool {
    let count = unicorn
        .get_data()
        .windows_module_refcounts
        .get(&module)
        .copied()
        .unwrap_or_default();
    if count >= MAX_WINDOWS_MODULE_REFERENCES {
        unicorn.get_data_mut().windows_last_error = ERROR_NOT_ENOUGH_MEMORY;
        return false;
    }
    unicorn
        .get_data_mut()
        .windows_module_refcounts
        .insert(module, count + 1);
    true
}

pub(in crate::x64) fn emulate_load_library_ex_w(unicorn: &mut Unicorn<'_, GuestState>) {
    const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x0000_0008;
    const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: u32 = 0x0000_0100;
    const LOAD_LIBRARY_SEARCH_FLAGS: u32 = 0x0000_1f00;
    const NON_EXECUTABLE_RESOURCE_FLAGS: u32 = 0x0000_0062;
    const VALID_FLAGS: u32 = 0x0000_3ffb;
    let result = (|| -> Result<Option<u64>, String> {
        let path_pointer = read_win64_import_argument(unicorn, 0)?;
        let file_handle = read_win64_import_argument(unicorn, 1)?;
        let flags = read_win64_import_argument(unicorn, 2)? as u32;
        if path_pointer == 0
            || file_handle != 0
            || flags & !VALID_FLAGS != 0
            || flags & NON_EXECUTABLE_RESOURCE_FLAGS != 0
            || flags & LOAD_WITH_ALTERED_SEARCH_PATH != 0 && flags & LOAD_LIBRARY_SEARCH_FLAGS != 0
        {
            unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
            return Ok(None);
        }
        let mut units = Vec::new();
        let mut terminated = false;
        for index in 0..260u64 {
            let address = path_pointer
                .checked_add(index * 2)
                .ok_or_else(|| "LoadLibraryExW path address overflow".to_string())?;
            let bytes = unicorn
                .mem_read_as_vec(address, 2)
                .map_err(|error| format!("LoadLibraryExW path read failed: {error}"))?;
            let unit = u16::from_le_bytes([bytes[0], bytes[1]]);
            if unit == 0 {
                terminated = true;
                break;
            }
            units.push(unit);
        }
        if !terminated {
            return Err("LoadLibraryExW path exceeds 259 UTF-16 code units".into());
        }
        let path = String::from_utf16(&units)
            .map_err(|_| "LoadLibraryExW path is not valid UTF-16".to_string())?;
        let path_bytes = path.as_bytes();
        let drive_absolute = path_bytes.len() >= 4
            && path_bytes[0].is_ascii_alphabetic()
            && path_bytes[1] == b':'
            && matches!(path_bytes[2], b'\\' | b'/');
        let unc_absolute = path_bytes.len() >= 2
            && matches!(path_bytes[0], b'\\' | b'/')
            && path_bytes[1] == path_bytes[0]
            && path[2..]
                .split(['\\', '/'])
                .take(3)
                .collect::<Vec<_>>()
                .as_slice()
                .iter()
                .all(|component| !component.is_empty())
            && path[2..].split(['\\', '/']).count() >= 3;
        let absolute = drive_absolute || unc_absolute;
        if flags & (LOAD_WITH_ALTERED_SEARCH_PATH | LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR) != 0
            && !absolute
        {
            unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
            return Ok(None);
        }
        let Some(module) = path
            .rsplit(['\\', '/'])
            .next()
            .filter(|name| !name.is_empty())
        else {
            unicorn.get_data_mut().windows_last_error = ERROR_MOD_NOT_FOUND;
            return Ok(None);
        };
        if module.eq_ignore_ascii_case("kernel32.dll") {
            Ok(Some(WINDOWS_KERNEL32_MODULE_TOKEN))
        } else {
            unicorn.get_data_mut().windows_last_error = ERROR_MOD_NOT_FOUND;
            Ok(None)
        }
    })();
    match result {
        Ok(Some(module)) if retain_windows_module_reference(unicorn, module) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, module);
        }
        Ok(_) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, 0);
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

pub(in crate::x64) fn emulate_load_library_a(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<Option<u64>, String> {
        let path_pointer = read_win64_import_argument(unicorn, 0)?;
        if path_pointer == 0 {
            unicorn.get_data_mut().windows_last_error = ERROR_MOD_NOT_FOUND;
            return Ok(None);
        }
        let mut path = Vec::new();
        let mut terminated = false;
        for index in 0..260u64 {
            let address = path_pointer
                .checked_add(index)
                .ok_or_else(|| "LoadLibraryA path address overflow".to_string())?;
            let byte = unicorn
                .mem_read_as_vec(address, 1)
                .map_err(|error| format!("LoadLibraryA path read failed: {error}"))?[0];
            if byte == 0 {
                terminated = true;
                break;
            }
            path.push(byte);
        }
        if !terminated {
            return Err("LoadLibraryA path exceeds 259 bytes".into());
        }
        if let Ok(requested) = std::str::from_utf8(&path) {
            if let Some(library) = guest_library_by_name(unicorn.get_data(), requested) {
                if !library.initialized {
                    return Err(
                        "LoadLibraryA requested a DLL while its initialization is incomplete"
                            .into(),
                    );
                }
                return Ok(Some(library.base));
            }
        }
        let Some(module) = path
            .rsplit(|byte| matches!(byte, b'\\' | b'/'))
            .next()
            .filter(|name| !name.is_empty())
        else {
            unicorn.get_data_mut().windows_last_error = ERROR_MOD_NOT_FOUND;
            return Ok(None);
        };
        if module.eq_ignore_ascii_case(b"kernel32.dll") {
            Ok(Some(WINDOWS_KERNEL32_MODULE_TOKEN))
        } else if module.eq_ignore_ascii_case(b"rgbranding.dll") {
            unicorn.get_data_mut().windows_last_error = ERROR_MOD_NOT_FOUND;
            Err(
                "external guest dependency unavailable: RGBranding.dll (LoadLibraryA does not host-load DLLs)"
                    .into(),
            )
        } else {
            unicorn.get_data_mut().windows_last_error = ERROR_MOD_NOT_FOUND;
            Ok(None)
        }
    })();
    match result {
        Ok(Some(module)) if retain_windows_module_reference(unicorn, module) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, module);
        }
        Ok(_) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, 0);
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

pub(super) fn emulate_free_library(unicorn: &mut Unicorn<'_, GuestState>) {
    let module = unicorn.reg_read(RegisterX86::RCX).unwrap_or_default();
    let count = unicorn
        .get_data()
        .windows_module_refcounts
        .get(&module)
        .copied()
        .unwrap_or_default();
    let pinned = unicorn.get_data().windows_pinned_modules.contains(&module);
    if count == 0 {
        if !pinned {
            unicorn.get_data_mut().windows_last_error = ERROR_INVALID_HANDLE;
        }
    } else if count == 1 {
        unicorn
            .get_data_mut()
            .windows_module_refcounts
            .remove(&module);
    } else {
        unicorn
            .get_data_mut()
            .windows_module_refcounts
            .insert(module, count - 1);
    }
    // Manifest-backed dependency images and modeled system modules are pinned
    // for the guest-engine lifetime. FreeLibrary consumes exactly one logical
    // LoadLibrary reference while preserving the mapped module and exports.
    let _ = unicorn.reg_write(RegisterX86::RAX, u64::from(count != 0 || pinned));
}

pub(super) fn emulate_get_module_handle_w(unicorn: &mut Unicorn<'_, GuestState>) {
    let pointer = unicorn.reg_read(RegisterX86::RCX).unwrap_or_default();
    let fail = |unicorn: &mut Unicorn<'_, GuestState>| {
        unicorn.get_data_mut().windows_last_error = ERROR_MOD_NOT_FOUND;
        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
    };
    let returned = if pointer == 0 {
        unicorn.get_data().image_region.map(|(start, _)| start)
    } else {
        let mut units = Vec::new();
        let mut terminated = false;
        for index in 0..128u64 {
            let Some(address) = pointer.checked_add(index.saturating_mul(2)) else {
                break;
            };
            if !guest_range_has_permission(unicorn, address, 2, Prot::READ).unwrap_or(false) {
                break;
            }
            let Ok(bytes) = unicorn.mem_read_as_vec(address, 2) else {
                break;
            };
            let unit = u16::from_le_bytes([bytes[0], bytes[1]]);
            if unit == 0 {
                terminated = true;
                break;
            }
            units.push(unit);
        }
        if !terminated {
            None
        } else if let Ok(name) = String::from_utf16(&units) {
            let basename = name
                .rsplit(['\\', '/'])
                .next()
                .filter(|basename| !basename.is_empty());
            match basename {
                Some(name) if name.eq_ignore_ascii_case("kernel32.dll") => {
                    Some(WINDOWS_KERNEL32_MODULE_TOKEN)
                }
                Some(name) if name.eq_ignore_ascii_case("ntdll.dll") => {
                    Some(WINDOWS_NTDLL_MODULE_TOKEN)
                }
                // This API-set lookup is an optional capability probe. Keep
                // it unavailable so the guest takes its modeled fallback.
                _ => guest_library_by_name(unicorn.get_data(), &name).map(|library| library.base),
            }
        } else {
            None
        }
    };
    if let Some(returned) = returned {
        let _ = unicorn.reg_write(RegisterX86::RAX, returned);
    } else {
        fail(unicorn);
    }
}

pub(super) fn emulate_get_module_handle_ex_a(unicorn: &mut Unicorn<'_, GuestState>) {
    const PIN: u32 = 0x1;
    const UNCHANGED_REFCOUNT: u32 = 0x2;
    const FROM_ADDRESS: u32 = 0x4;
    const VALID_FLAGS: u32 = PIN | UNCHANGED_REFCOUNT | FROM_ADDRESS;

    let flags = unicorn.reg_read(RegisterX86::RCX).unwrap_or(u64::MAX) as u32;
    let name_or_address = unicorn.reg_read(RegisterX86::RDX).unwrap_or_default();
    let output = unicorn.reg_read(RegisterX86::R8).unwrap_or_default();
    let fail = |unicorn: &mut Unicorn<'_, GuestState>, error: u32| {
        unicorn.get_data_mut().windows_last_error = error;
        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
    };

    if flags & !VALID_FLAGS != 0
        || flags & PIN != 0 && flags & UNCHANGED_REFCOUNT != 0
        || output == 0
    {
        fail(unicorn, ERROR_INVALID_PARAMETER);
        return;
    }

    let module = if flags & FROM_ADDRESS != 0 {
        guest_module_from_address(unicorn.get_data(), name_or_address)
    } else if name_or_address == 0 {
        unicorn.get_data().image_region.map(|(start, _)| start)
    } else {
        let mut bytes = Vec::new();
        let mut terminated = false;
        for index in 0..128u64 {
            let Some(address) = name_or_address.checked_add(index) else {
                break;
            };
            let Ok(value) = unicorn.mem_read_as_vec(address, 1) else {
                break;
            };
            if value[0] == 0 {
                terminated = true;
                break;
            }
            bytes.push(value[0]);
        }
        if terminated && bytes.eq_ignore_ascii_case(b"kernel32.dll") {
            Some(WINDOWS_KERNEL32_MODULE_TOKEN)
        } else if terminated {
            std::str::from_utf8(&bytes)
                .ok()
                .and_then(|name| guest_library_by_name(unicorn.get_data(), name))
                .map(|library| library.base)
        } else {
            None
        }
    };

    let Some(module) = module else {
        fail(unicorn, ERROR_MOD_NOT_FOUND);
        return;
    };
    if !guest_range_has_permission(unicorn, output, 8, Prot::WRITE).unwrap_or(false) {
        fail(unicorn, ERROR_INVALID_PARAMETER);
        return;
    }
    if flags & PIN != 0 {
        unicorn.get_data_mut().windows_pinned_modules.insert(module);
    } else if flags & UNCHANGED_REFCOUNT == 0 && !retain_windows_module_reference(unicorn, module) {
        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
        return;
    }
    if unicorn.mem_write(output, &module.to_le_bytes()).is_err() {
        fail(unicorn, ERROR_INVALID_PARAMETER);
        return;
    }
    let _ = unicorn.reg_write(RegisterX86::RAX, 1);
}

pub(super) fn emulate_get_module_handle_ex_w(unicorn: &mut Unicorn<'_, GuestState>) {
    const PIN: u32 = 0x1;
    const UNCHANGED_REFCOUNT: u32 = 0x2;
    const FROM_ADDRESS: u32 = 0x4;
    const VALID_FLAGS: u32 = PIN | UNCHANGED_REFCOUNT | FROM_ADDRESS;

    let flags = unicorn.reg_read(RegisterX86::RCX).unwrap_or(u64::MAX) as u32;
    let name_or_address = unicorn.reg_read(RegisterX86::RDX).unwrap_or_default();
    let output = unicorn.reg_read(RegisterX86::R8).unwrap_or_default();
    let fail = |unicorn: &mut Unicorn<'_, GuestState>, error: u32| {
        unicorn.get_data_mut().windows_last_error = error;
        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
    };

    if flags & !VALID_FLAGS != 0
        || flags & PIN != 0 && flags & UNCHANGED_REFCOUNT != 0
        || output == 0
    {
        fail(unicorn, ERROR_INVALID_PARAMETER);
        return;
    }
    if !guest_range_has_permission(unicorn, output, 8, Prot::WRITE).unwrap_or(false) {
        fail(unicorn, ERROR_INVALID_PARAMETER);
        return;
    }

    let module = if flags & FROM_ADDRESS != 0 {
        guest_module_from_address(unicorn.get_data(), name_or_address)
    } else if name_or_address == 0 {
        unicorn.get_data().image_region.map(|(start, _)| start)
    } else {
        let mut units = Vec::new();
        let mut terminated = false;
        for index in 0..128u64 {
            let Some(address) = name_or_address.checked_add(index.saturating_mul(2)) else {
                break;
            };
            if !guest_range_has_permission(unicorn, address, 2, Prot::READ).unwrap_or(false) {
                break;
            }
            let Ok(bytes) = unicorn.mem_read_as_vec(address, 2) else {
                break;
            };
            let unit = u16::from_le_bytes([bytes[0], bytes[1]]);
            if unit == 0 {
                terminated = true;
                break;
            }
            units.push(unit);
        }
        if !terminated {
            None
        } else if String::from_utf16(&units)
            .is_ok_and(|name| name.eq_ignore_ascii_case("kernel32.dll"))
        {
            Some(WINDOWS_KERNEL32_MODULE_TOKEN)
        } else {
            String::from_utf16(&units)
                .ok()
                .and_then(|name| guest_library_by_name(unicorn.get_data(), &name))
                .map(|library| library.base)
        }
    };

    let Some(module) = module else {
        fail(unicorn, ERROR_MOD_NOT_FOUND);
        return;
    };
    if flags & PIN != 0 {
        unicorn.get_data_mut().windows_pinned_modules.insert(module);
    } else if flags & UNCHANGED_REFCOUNT == 0 && !retain_windows_module_reference(unicorn, module) {
        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
        return;
    }
    if unicorn.mem_write(output, &module.to_le_bytes()).is_err() {
        fail(unicorn, ERROR_INVALID_PARAMETER);
        return;
    }
    let _ = unicorn.reg_write(RegisterX86::RAX, 1);
}

pub(super) fn emulate_get_module_file_name_w(unicorn: &mut Unicorn<'_, GuestState>) {
    let module = unicorn.reg_read(RegisterX86::RCX).unwrap_or(u64::MAX);
    let output = unicorn.reg_read(RegisterX86::RDX).unwrap_or_default();
    let capacity = unicorn.reg_read(RegisterX86::R8).unwrap_or_default() as u32;
    let image_base = unicorn.get_data().image_region.map(|region| region.0);
    let real_path = unicorn
        .get_data()
        .loaded_libraries
        .iter()
        .find(|(_, library)| library.base == module)
        .map(|(name, _)| name.replace('/', "\\"));
    let path = if (module == 0 && image_base.is_some()) || Some(module) == image_base {
        Some(r"C:\AEXCompat\guest-plugin.aex")
    } else if module == WINDOWS_KERNEL32_MODULE_TOKEN {
        Some(r"C:\Windows\System32\kernel32.dll")
    } else if module == WINDOWS_NTDLL_MODULE_TOKEN {
        Some(r"C:\Windows\System32\ntdll.dll")
    } else {
        real_path.as_deref()
    };
    let fail = |unicorn: &mut Unicorn<'_, GuestState>, error: u32| {
        unicorn.get_data_mut().windows_last_error = error;
        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
    };
    let Some(path) = path else {
        fail(unicorn, ERROR_MOD_NOT_FOUND);
        return;
    };
    if output == 0 {
        fail(unicorn, ERROR_INVALID_PARAMETER);
        return;
    }
    if capacity == 0 {
        fail(unicorn, ERROR_INSUFFICIENT_BUFFER);
        return;
    }

    let units = path.encode_utf16().collect::<Vec<_>>();
    let truncated = units.len() + 1 > capacity as usize;
    let copied = units.len().min(capacity.saturating_sub(1) as usize);
    let mut bytes = Vec::with_capacity((copied + 1) * 2);
    for unit in &units[..copied] {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes.extend_from_slice(&0u16.to_le_bytes());
    if !guest_range_has_permission(unicorn, output, bytes.len() as u64, Prot::WRITE)
        .unwrap_or(false)
        || unicorn.mem_write(output, &bytes).is_err()
    {
        fail(unicorn, ERROR_INVALID_PARAMETER);
        return;
    }
    if truncated {
        unicorn.get_data_mut().windows_last_error = ERROR_INSUFFICIENT_BUFFER;
        let _ = unicorn.reg_write(RegisterX86::RAX, u64::from(capacity));
    } else {
        let _ = unicorn.reg_write(RegisterX86::RAX, copied as u64);
    }
}

pub(super) fn emulate_load_library_w(unicorn: &mut Unicorn<'_, GuestState>) {
    let pointer = unicorn.reg_read(RegisterX86::RCX).unwrap_or_default();
    let fail = |unicorn: &mut Unicorn<'_, GuestState>, error: u32| {
        unicorn.get_data_mut().windows_last_error = error;
        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
    };
    if pointer == 0 {
        fail(unicorn, ERROR_INVALID_PARAMETER);
        return;
    }
    let mut units = Vec::new();
    let mut terminated = false;
    for index in 0..512u64 {
        let Some(address) = pointer.checked_add(index * 2) else {
            break;
        };
        let Ok(bytes) = unicorn.mem_read_as_vec(address, 2) else {
            break;
        };
        let unit = u16::from_le_bytes([bytes[0], bytes[1]]);
        if unit == 0 {
            terminated = true;
            break;
        }
        units.push(unit);
    }
    if !terminated {
        fail(unicorn, ERROR_INVALID_PARAMETER);
        return;
    }
    let Ok(name) = String::from_utf16(&units) else {
        fail(unicorn, ERROR_INVALID_PARAMETER);
        return;
    };
    let normalized = name.replace('/', "\\");
    let path_qualified =
        normalized.contains('\\') || normalized.as_bytes().get(1).copied() == Some(b':');
    let module = if path_qualified {
        if normalized.eq_ignore_ascii_case(r"C:\Windows\System32\kernel32.dll") {
            Some(WINDOWS_KERNEL32_MODULE_TOKEN)
        } else if normalized.eq_ignore_ascii_case(r"C:\AEXCompat\guest-plugin.aex") {
            unicorn.get_data().image_region.map(|region| region.0)
        } else {
            None
        }
    } else {
        let completed = if normalized.contains('.') {
            normalized
        } else {
            format!("{normalized}.dll")
        };
        if completed.eq_ignore_ascii_case("kernel32.dll") {
            Some(WINDOWS_KERNEL32_MODULE_TOKEN)
        } else if completed.eq_ignore_ascii_case("guest-plugin.aex") {
            unicorn.get_data().image_region.map(|region| region.0)
        } else {
            None
        }
    };
    let Some(module) = module else {
        fail(unicorn, ERROR_MOD_NOT_FOUND);
        return;
    };
    if retain_windows_module_reference(unicorn, module) {
        let _ = unicorn.reg_write(RegisterX86::RAX, module);
    } else {
        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
    }
}

pub(super) fn emulate_get_proc_address(unicorn: &mut Unicorn<'_, GuestState>) {
    let module = unicorn.reg_read(RegisterX86::RCX).unwrap_or_default();
    let pointer = unicorn.reg_read(RegisterX86::RDX).unwrap_or_default();
    let fail = |unicorn: &mut Unicorn<'_, GuestState>, error: u32| {
        unicorn.get_data_mut().windows_last_error = error;
        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
    };

    let real_module = unicorn
        .get_data()
        .loaded_libraries
        .values()
        .find(|library| library.base == module);
    if real_module.is_none()
        && module != WINDOWS_KERNEL32_MODULE_TOKEN
        && module != WINDOWS_NTDLL_MODULE_TOKEN
    {
        fail(unicorn, ERROR_MOD_NOT_FOUND);
        return;
    }
    if pointer <= u64::from(u16::MAX) {
        let address = real_module
            .and_then(|library| library.ordinal_exports.get(&(pointer as u32)))
            .filter(|address| {
                real_module.is_some_and(|library| (library.base..library.end).contains(address))
            })
            .copied();
        if let Some(address) = address {
            let _ = unicorn.reg_write(RegisterX86::RAX, address);
        } else {
            fail(unicorn, ERROR_PROC_NOT_FOUND);
        }
        return;
    }

    let mut bytes = Vec::new();
    let mut terminated = false;
    for index in 0..128u64 {
        let Some(address) = pointer.checked_add(index) else {
            break;
        };
        let Ok(value) = unicorn.mem_read_as_vec(address, 1) else {
            break;
        };
        if value[0] == 0 {
            terminated = true;
            break;
        }
        bytes.push(value[0]);
    }
    if let Some(library) = unicorn
        .get_data()
        .loaded_libraries
        .values()
        .find(|library| library.base == module)
    {
        let address = if terminated {
            std::str::from_utf8(&bytes)
                .ok()
                .and_then(|name| library.exports.get(name))
                .filter(|address| (library.base..library.end).contains(address))
                .copied()
        } else {
            None
        };
        if let Some(address) = address {
            let _ = unicorn.reg_write(RegisterX86::RAX, address);
        } else {
            fail(unicorn, ERROR_PROC_NOT_FOUND);
        }
        return;
    }
    let dynamic = if module == WINDOWS_KERNEL32_MODULE_TOKEN && terminated {
        match bytes.as_slice() {
            b"InitializeConditionVariable" => Some(HOST_INITIALIZE_CONDITION_VARIABLE),
            b"SleepConditionVariableCS" => Some(HOST_SLEEP_CONDITION_VARIABLE_CS),
            b"WakeConditionVariable" => Some(HOST_WAKE_CONDITION_VARIABLE),
            b"WakeAllConditionVariable" => Some(HOST_WAKE_ALL_CONDITION_VARIABLE),
            b"FlsAlloc" => Some(HOST_DYNAMIC_FLS_ALLOC),
            _ => None,
        }
    } else {
        None
    };
    if let Some(dynamic) = dynamic {
        // GetProcAddress leaves last error unspecified on success. Preserve the
        // guest's value so capability probes cannot erase an earlier error.
        let _ = unicorn.reg_write(RegisterX86::RAX, dynamic);
    } else {
        fail(unicorn, ERROR_PROC_NOT_FOUND);
    }
}

pub(super) fn emulate_load_library_ex_a(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        let pointer = read_win64_import_argument(unicorn, 0)?;
        let file = read_win64_import_argument(unicorn, 1)?;
        let flags = read_win64_import_argument(unicorn, 2)? as u32;
        if pointer == 0 || file != 0 {
            unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
            return Ok(0);
        }
        // Supported executable searches: default or System32 only. Other valid
        // resource/search policies need their own semantics, not a false miss.
        if flags != 0 && flags != 0x800 {
            return Err(format!("unsupported LoadLibraryExA flags {flags:#x}"));
        }
        let path = read_crt_stdio_c_string(unicorn, pointer, 1025, "LoadLibraryExA path")?;
        if !path.is_ascii() {
            return Err("unsupported LoadLibraryExA path encoding".into());
        }
        let mut path = String::from_utf8(path)
            .unwrap()
            .replace('\\', "/")
            .to_ascii_lowercase();
        if path.is_empty() {
            unicorn.get_data_mut().windows_last_error = ERROR_MOD_NOT_FOUND;
            return Ok(0);
        }
        let basename = path.rsplit('/').next().unwrap();
        if !basename.contains('.') {
            path.push_str(".dll");
        } else if path.ends_with('.') {
            path.pop();
        }
        // An existing basename wins before directory search policy is applied.
        if let Some(library) = guest_library_by_name(unicorn.get_data(), &path) {
            if !library.initialized {
                return Err("LoadLibraryExA DLL initialization incomplete".into());
            }
            return Ok(library.base);
        }
        if flags == 0x800 && !path.contains('/') && !path.contains(':') {
            path = format!("c:/windows/system32/{path}");
        }
        if let Some(library) = guest_library_by_name(unicorn.get_data(), &path) {
            if !library.initialized {
                return Err("LoadLibraryExA DLL initialization incomplete".into());
            }
            // Explicit dependency images are pinned for the engine lifetime.
            return Ok(library.base);
        }
        if path == "kernel32.dll" || path == "c:/windows/system32/kernel32.dll" {
            return Ok(WINDOWS_KERNEL32_MODULE_TOKEN);
        }
        unicorn.get_data_mut().windows_last_error = ERROR_MOD_NOT_FOUND;
        Ok(0)
    })()
    .map(|module| {
        if module == 0 || retain_windows_module_reference(unicorn, module) {
            module
        } else {
            0
        }
    });
    finish_guest_stdio(unicorn, result);
}

pub(super) fn emulate_get_module_handle_a(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        let pointer = read_win64_import_argument(unicorn, 0)?;
        let module = if pointer == 0 {
            unicorn.get_data().image_region.map(|(start, _)| start)
        } else {
            let bytes = read_strncpy_s_source(unicorn, pointer, 128)?;
            let Some(end) = bytes.iter().position(|b| *b == 0) else {
                return Err("GetModuleHandleA name exceeds bound".into());
            };
            let (name, malformed) =
                encoding_rs::SHIFT_JIS.decode_without_bom_handling(&bytes[..end]);
            if malformed {
                return Err("GetModuleHandleA name has invalid ANSI encoding".into());
            }
            let basename = name.rsplit(['\\', '/']).next().unwrap_or("");
            if basename.eq_ignore_ascii_case("kernel32.dll") {
                Some(WINDOWS_KERNEL32_MODULE_TOKEN)
            } else if basename.eq_ignore_ascii_case("ntdll.dll") {
                Some(WINDOWS_NTDLL_MODULE_TOKEN)
            } else {
                guest_library_by_name(unicorn.get_data(), &name).map(|library| library.base)
            }
        };
        if module.is_none() {
            unicorn.get_data_mut().windows_last_error = ERROR_MOD_NOT_FOUND;
        }
        Ok(module.unwrap_or(0))
    })();
    finish_guest_stdio(unicorn, result);
}
