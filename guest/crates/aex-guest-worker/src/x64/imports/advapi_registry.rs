//! Guest registry, security descriptors, and user identity imports.

use super::dispatch::LegacyWin64Import;
use super::helpers::{guest_range_has_permission, read_win64_import_argument};
use super::string_locale::encode_shift_jis_with_default;
use crate::x64::acl::{GuestObjectSecurity, acl_read, read_guest_object_security};
use crate::x64::callbacks::read_crt_stdio_c_string;
use crate::x64::files::finish_guest_stdio;
use crate::x64::types::GuestState;
use crate::x64::{ERROR_INVALID_PARAMETER, Prot, RegisterX86, Unicorn};

// The guest begins with an empty application registry. No host registry,
// installation records or activation data are synthesized. Application-created
// keys live only in this guest session; performance pseudo-keys are unsupported.
fn guest_registry_predefined_key(key: u64) -> bool {
    matches!(
        key,
        0xffff_ffff_8000_0000..=0xffff_ffff_8000_0003 | 0xffff_ffff_8000_0005
    )
}

pub(super) fn emulate_reg_open_key_ex_a(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        let key = read_win64_import_argument(unicorn, 0)?;
        let subkey = read_win64_import_argument(unicorn, 1)?;
        let options = read_win64_import_argument(unicorn, 2)? as u32;
        let access = read_win64_import_argument(unicorn, 3)? as u32;
        let output = read_win64_import_argument(unicorn, 4)?;
        if unicorn
            .get_data()
            .registry
            .resolve(key, access & 0x300)
            .is_err()
        {
            return Ok(6);
        }
        if options != 0 {
            return Err(format!("RegOpenKeyExA unsupported options {options:#x}"));
        }
        if access & 0x300 == 0x300 {
            return Ok(87);
        }
        if output == 0 {
            return Ok(87);
        }
        if !guest_range_has_permission(unicorn, output, 8, Prot::WRITE)? {
            return Err("RegOpenKeyExA result is not writable".into());
        }
        let name = if subkey == 0 {
            Vec::new()
        } else {
            read_crt_stdio_c_string(unicorn, subkey, 32768, "RegOpenKeyExA subkey")?
        };
        let (status, handle) = if name.is_empty() && guest_registry_predefined_key(key) {
            (0, key)
        } else {
            match unicorn
                .get_data_mut()
                .registry
                .open(key, &name, access, false)
            {
                Ok((handle, _)) => (0, handle),
                Err(status) => (status as u64, 0),
            }
        };
        unicorn
            .mem_write(output, &u64::to_le_bytes(handle))
            .map_err(|error| format!("RegOpenKeyExA output: {error}"))?;
        Ok(status)
    })();
    finish_registry_import(unicorn, result);
}

pub(super) fn emulate_reg_close_key(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = read_win64_import_argument(unicorn, 0).and_then(|key| {
        if guest_registry_predefined_key(key) {
            Ok(0)
        } else {
            Ok(match unicorn.get_data_mut().registry.close(key) {
                Ok(()) => 0,
                Err(error) => error as u64,
            })
        }
    });
    finish_registry_import(unicorn, result);
}

fn finish_registry_import(unicorn: &mut Unicorn<'_, GuestState>, result: Result<u64, String>) {
    match result {
        Ok(status) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, status);
        }
        Err(error) => {
            if unicorn.get_data().callback_error.is_none() {
                unicorn.get_data_mut().callback_error = Some(error);
            }
            let _ = unicorn.emu_stop();
        }
    }
}

// Win64 absolute SECURITY_DESCRIPTOR: four header bytes, four padding bytes,
// followed by owner/group/SACL/DACL pointers. This initializes guest data only;
// it does not change host permissions or grant access to a kernel object.
pub(super) fn emulate_initialize_security_descriptor(unicorn: &mut Unicorn<'_, GuestState>) {
    let output = unicorn.reg_read(RegisterX86::RCX).unwrap_or_default();
    let revision = unicorn.reg_read(RegisterX86::RDX).unwrap_or_default() as u32;
    let error = if revision != 1 {
        Some(1305u32)
    }
    // ERROR_UNKNOWN_REVISION
    else if output == 0
        || !guest_range_has_permission(unicorn, output, 40, Prot::WRITE).unwrap_or(false)
    {
        Some(ERROR_INVALID_PARAMETER)
    } else {
        let mut descriptor = [0u8; 40];
        descriptor[0] = 1;
        unicorn
            .mem_write(output, &descriptor)
            .err()
            .map(|_| ERROR_INVALID_PARAMETER)
    };
    if let Some(error) = error {
        unicorn.get_data_mut().windows_last_error = error;
        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
    } else {
        let _ = unicorn.reg_write(RegisterX86::RAX, 1);
    }
}

pub(super) fn emulate_set_security_descriptor_dacl(unicorn: &mut Unicorn<'_, GuestState>) {
    let output = unicorn.reg_read(RegisterX86::RCX).unwrap_or_default();
    let present = unicorn.reg_read(RegisterX86::RDX).unwrap_or_default() as u32 != 0;
    let dacl = unicorn.reg_read(RegisterX86::R8).unwrap_or_default();
    let defaulted = unicorn.reg_read(RegisterX86::R9).unwrap_or_default() as u32 != 0;
    let result = (|| -> Result<(), u32> {
        if output == 0
            || !guest_range_has_permission(unicorn, output, 40, Prot::READ | Prot::WRITE)
                .unwrap_or(false)
        {
            return Err(ERROR_INVALID_PARAMETER);
        }
        let mut descriptor = [0u8; 40];
        unicorn
            .mem_read(output, &mut descriptor)
            .map_err(|_| ERROR_INVALID_PARAMETER)?;
        if descriptor[0] != 1 {
            return Err(1305);
        }
        let mut control = u16::from_le_bytes([descriptor[2], descriptor[3]]);
        if control & 0x8000 != 0 {
            return Err(1338);
        } // self-relative descriptor is not accepted
        if present {
            control = (control | 0x4) & !0x8;
            if defaulted {
                control |= 0x8;
            }
            // Preserve a reference, including NULL; this setter neither copies
            // ACL bytes nor makes an access decision for any object.
            descriptor[32..40].copy_from_slice(&dacl.to_le_bytes());
        } else {
            control &= !0x4; // pointer and defaulted arguments are ignored
        }
        descriptor[2..4].copy_from_slice(&control.to_le_bytes());
        unicorn
            .mem_write(output, &descriptor)
            .map_err(|_| ERROR_INVALID_PARAMETER)
    })();
    match result {
        Ok(()) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, 1);
        }
        Err(error) => {
            unicorn.get_data_mut().windows_last_error = error;
            let _ = unicorn.reg_write(RegisterX86::RAX, 0);
        }
    }
}

pub(super) fn emulate_get_user_name(unicorn: &mut Unicorn<'_, GuestState>, wide: bool) {
    let result = (|| -> Result<u64, String> {
        let output = read_win64_import_argument(unicorn, 0)?;
        let size_pointer = read_win64_import_argument(unicorn, 1)?;
        if size_pointer == 0
            || !guest_range_has_permission(unicorn, size_pointer, 4, Prot::READ | Prot::WRITE)?
        {
            unicorn.get_data_mut().windows_last_error = 998;
            return Ok(0);
        }
        let mut size = [0; 4];
        unicorn
            .mem_read(size_pointer, &mut size)
            .map_err(|e| e.to_string())?;
        let capacity = u32::from_le_bytes(size);
        // No guest impersonation support exists: map the executing host account,
        // independently of mutable environment variables. Never invent an identity.
        let mut name = aex_host_identity::current_username()?;
        if name.is_empty() || name.len() > 256 || name.contains(&0) {
            return Err("host user name is not representable by GetUserName".into());
        }
        name.push(0);
        let (bytes, required) = if wide {
            let required = name.len() as u32;
            (
                name.into_iter()
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<u8>>(),
                required,
            )
        } else {
            let unicode = String::from_utf16(&name)
                .map_err(|_| "host user name contains invalid UTF-16".to_string())?;
            let (bytes, substituted) = encode_shift_jis_with_default(&unicode, b'?');
            if substituted {
                return Err(
                    "host user name is not representable in the guest ANSI codepage".into(),
                );
            }
            let required = bytes.len() as u32;
            (bytes, required)
        };
        if capacity < required {
            unicorn
                .mem_write(size_pointer, &required.to_le_bytes())
                .map_err(|e| e.to_string())?;
            unicorn.get_data_mut().windows_last_error = 122;
            return Ok(0);
        }
        if output == 0
            || !guest_range_has_permission(unicorn, output, bytes.len() as u64, Prot::WRITE)?
        {
            unicorn.get_data_mut().windows_last_error = 998;
            return Ok(0);
        }
        unicorn
            .mem_write(output, &bytes)
            .map_err(|e| e.to_string())?;
        unicorn
            .mem_write(size_pointer, &required.to_le_bytes())
            .map_err(|e| e.to_string())?;
        Ok(1)
    })();
    finish_guest_stdio(unicorn, result);
}

pub(super) fn emulate_reg_create_key_ex_a(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        let key = read_win64_import_argument(unicorn, 0)?;
        let name = read_win64_import_argument(unicorn, 1)?;
        let reserved = read_win64_import_argument(unicorn, 2)? as u32;
        let class = read_win64_import_argument(unicorn, 3)?;
        let options = read_win64_import_argument(unicorn, 4)? as u32;
        let access = read_win64_import_argument(unicorn, 5)? as u32;
        let security = read_win64_import_argument(unicorn, 6)?;
        let output = read_win64_import_argument(unicorn, 7)?;
        let disposition = read_win64_import_argument(unicorn, 8)?;
        if reserved != 0 || output == 0 || access & 0x300 == 0x300 {
            return Ok(87);
        }
        if options != 0 || class != 0 {
            return Err(format!(
                "RegCreateKeyExA unsupported options={options:#x} class={class:#x} security={security:#x}"
            ));
        }
        if !guest_range_has_permission(unicorn, output, 8, Prot::WRITE)?
            || (disposition != 0
                && !guest_range_has_permission(unicorn, disposition, 4, Prot::WRITE)?)
        {
            return Err("RegCreateKeyExA outputs not writable".into());
        }
        if disposition != 0
            && disposition < output.saturating_add(8)
            && output < disposition.saturating_add(4)
        {
            return Err("RegCreateKeyExA outputs overlap".into());
        }
        let name = if name == 0 {
            Vec::new()
        } else {
            read_crt_stdio_c_string(unicorn, name, 32768, "RegCreateKeyExA name")?
        };
        if !name.is_ascii() {
            return Err("RegCreateKeyExA non-ASCII key names unsupported".into());
        }
        let attributes = read_guest_object_security(unicorn, security)?;
        let policy = attributes
            .as_ref()
            .map(GuestObjectSecurity::registry_security)
            .transpose()?
            .flatten();
        let inherit_handle = attributes
            .as_ref()
            .is_some_and(|attrs| attrs.inherit_handle);
        let (handle, created) = match unicorn.get_data_mut().registry.open_with_security(
            key,
            &name,
            access,
            true,
            policy,
            inherit_handle,
        ) {
            Ok(value) => value,
            Err(error) => return Ok(error as u64),
        };
        unicorn
            .mem_write(output, &handle.to_le_bytes())
            .map_err(|e| e.to_string())?;
        if disposition != 0 {
            unicorn
                .mem_write(
                    disposition,
                    &(if created { 1u32 } else { 2u32 }).to_le_bytes(),
                )
                .map_err(|e| e.to_string())?;
        }
        Ok(0)
    })();
    finish_registry_import(unicorn, result);
}

pub(super) fn emulate_registry_value_a(
    unicorn: &mut Unicorn<'_, GuestState>,
    implementation: LegacyWin64Import,
) {
    let result = (|| -> Result<u64, String> {
        let key = read_win64_import_argument(unicorn, 0)?;
        let name = read_win64_import_argument(unicorn, 1)?;
        let reserved = read_win64_import_argument(unicorn, 2)?;
        let fourth = read_win64_import_argument(unicorn, 3)?;
        let data = read_win64_import_argument(unicorn, 4)?;
        let sixth = read_win64_import_argument(unicorn, 5)?;
        if reserved != 0 {
            return Ok(87);
        }
        let name = if name == 0 {
            Vec::new()
        } else {
            read_crt_stdio_c_string(unicorn, name, 16384, "registry value name")?
        };
        if !name.is_ascii() {
            return Err("non-ASCII registry value names unsupported".into());
        }
        if matches!(implementation, LegacyWin64Import::RegSetValueExA) {
            let size = sixth as u32 as u64;
            if data == 0 && size != 0 {
                return Ok(87);
            }
            if size > 1024 * 1024 {
                return Ok(8);
            }
            let kind = fourth as u32;
            if kind > 11 {
                return Err(format!("registry value type {kind} unsupported"));
            }
            let mut bytes = if size == 0 {
                Vec::new()
            } else {
                acl_read(unicorn, data, size)?
            };
            if matches!(kind, 1 | 2 | 7) {
                let (text, _, invalid) = encoding_rs::SHIFT_JIS.decode(&bytes);
                if invalid {
                    return Err("invalid CP932 registry string".into());
                }
                bytes = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            }
            return Ok(
                match unicorn
                    .get_data_mut()
                    .registry
                    .set_value(key, &name, kind, bytes)
                {
                    Ok(()) => 0,
                    Err(error) => error as u64,
                },
            );
        }
        if data != 0 && sixth == 0 {
            return Ok(87);
        }
        let (kind, mut bytes) = match unicorn.get_data().registry.query_value(key, &name) {
            Ok(value) => value.clone(),
            Err(error) => return Ok(error as u64),
        };
        if matches!(kind, 1 | 2 | 7) {
            let units = bytes
                .chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect::<Vec<_>>();
            let text = String::from_utf16(&units).map_err(|_| "invalid UTF16 registry string")?;
            let (encoded, _, invalid) = encoding_rs::SHIFT_JIS.encode(&text);
            if invalid {
                return Err("registry string cannot be encoded in CP932".into());
            }
            bytes = encoded.into_owned();
        }
        let capacity = if data != 0 {
            let raw = acl_read(unicorn, sixth, 4)?;
            u32::from_le_bytes(raw.try_into().unwrap()) as usize
        } else {
            0
        };
        let copy_data = data != 0 && capacity >= bytes.len();
        let outputs = [
            (fourth, 4u64),
            (sixth, 4u64),
            (if copy_data { data } else { 0 }, bytes.len() as u64),
        ];
        for (index, &(address, size)) in outputs.iter().enumerate() {
            if address == 0 || size == 0 {
                continue;
            }
            if !guest_range_has_permission(unicorn, address, size, Prot::WRITE)? {
                return Err("registry query output is not writable".into());
            }
            for &(other, length) in &outputs[..index] {
                if other != 0
                    && length != 0
                    && address < other.saturating_add(length)
                    && other < address.saturating_add(size)
                {
                    return Err("registry query outputs overlap".into());
                }
            }
        }
        if fourth != 0 {
            unicorn
                .mem_write(fourth, &kind.to_le_bytes())
                .map_err(|e| e.to_string())?;
        }
        if sixth != 0 {
            unicorn
                .mem_write(sixth, &(bytes.len() as u32).to_le_bytes())
                .map_err(|e| e.to_string())?;
        }
        if copy_data && !bytes.is_empty() {
            unicorn.mem_write(data, &bytes).map_err(|e| e.to_string())?;
        }
        Ok(if data != 0 && !copy_data { 234 } else { 0 })
    })();
    finish_registry_import(unicorn, result);
}
