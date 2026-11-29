//! Winsock lifecycle and guest-owned host name records.

use super::helpers::{guest_range_has_permission, read_win64_import_argument};
use crate::x64::callbacks::read_crt_stdio_c_string;
use crate::x64::files::finish_guest_stdio;
use crate::x64::types::GuestState;
use crate::x64::{Prot, RegisterX86, Unicorn};

const WINDOWS_WSADATA_X64_SIZE: u64 = 408;

const WINDOWS_WSA_VERSION_2_2: u16 = 0x0202;

pub(in crate::x64) const WINDOWS_WSAEFAULT: u32 = 10_014;

pub(in crate::x64) const WINDOWS_WSAEPROCLIM: u32 = 10_067;

pub(in crate::x64) const WINDOWS_WSAVERNOTSUPPORTED: u32 = 10_092;

pub(in crate::x64) const WINDOWS_WSANOTINITIALISED: u32 = 10_093;

pub(in crate::x64) const MAX_WINDOWS_SOCKET_STARTUPS: u32 = 1_024;

pub(super) fn emulate_wsa_startup(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u32, String> {
        let requested = read_win64_import_argument(unicorn, 0)? as u16;
        let output = read_win64_import_argument(unicorn, 1)?;
        if !matches!(requested, 0x0001 | 0x0101 | 0x0002 | 0x0102 | 0x0202) {
            return Ok(WINDOWS_WSAVERNOTSUPPORTED);
        }
        if output == 0
            || !guest_range_has_permission(unicorn, output, WINDOWS_WSADATA_X64_SIZE, Prot::WRITE)?
        {
            return Ok(WINDOWS_WSAEFAULT);
        }
        let count = unicorn.get_data().windows_socket_startups;
        if count >= MAX_WINDOWS_SOCKET_STARTUPS {
            return Ok(WINDOWS_WSAEPROCLIM);
        }
        let next_count = count + 1;
        let mut data = [0u8; WINDOWS_WSADATA_X64_SIZE as usize];
        data[0..2].copy_from_slice(&requested.to_le_bytes());
        data[2..4].copy_from_slice(&WINDOWS_WSA_VERSION_2_2.to_le_bytes());
        let description = b"AEXCompat deterministic Winsock 2.2 guest";
        data[16..16 + description.len()].copy_from_slice(description);
        let status = b"Running";
        data[273..273 + status.len()].copy_from_slice(status);
        unicorn
            .mem_write(output, &data)
            .map_err(|error| format!("write WSAStartup WSADATA: {error}"))?;
        unicorn.get_data_mut().windows_socket_startups = next_count;
        Ok(0)
    })();
    match result {
        Ok(code) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, u64::from(code));
        }
        Err(error) => {
            if unicorn.get_data().callback_error.is_none() {
                unicorn.get_data_mut().callback_error = Some(error);
            }
            let _ = unicorn.reg_write(RegisterX86::RAX, u64::from(WINDOWS_WSAEFAULT));
            let _ = unicorn.emu_stop();
        }
    }
}

pub(super) fn emulate_wsa_cleanup(unicorn: &mut Unicorn<'_, GuestState>) {
    let count = unicorn.get_data().windows_socket_startups;
    let code = if count == 0 {
        unicorn.get_data_mut().windows_last_error = WINDOWS_WSANOTINITIALISED;
        u32::MAX
    } else {
        unicorn.get_data_mut().windows_socket_startups = count - 1;
        0
    };
    let _ = unicorn.reg_write(RegisterX86::RAX, u64::from(code));
}

pub(super) fn emulate_gethostname(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        if unicorn.get_data().windows_socket_startups == 0 {
            unicorn.get_data_mut().windows_last_error = WINDOWS_WSANOTINITIALISED;
            return Ok(u32::MAX as u64);
        }
        let output = read_win64_import_argument(unicorn, 0)?;
        let capacity = read_win64_import_argument(unicorn, 1)? as u32 as i32;
        if output == 0 || capacity <= 0 {
            unicorn.get_data_mut().windows_last_error = WINDOWS_WSAEFAULT;
            return Ok(u32::MAX as u64);
        }
        let mut name = aex_host_identity::current_hostname()?;
        if name.is_empty() || name.contains(&0) {
            return Err("host name is not representable by gethostname".into());
        }
        name.push(0);
        if name.len() > capacity as usize
            || !guest_range_has_permission(unicorn, output, name.len() as u64, Prot::WRITE)?
        {
            unicorn.get_data_mut().windows_last_error = WINDOWS_WSAEFAULT;
            return Ok(u32::MAX as u64);
        }
        unicorn
            .mem_write(output, &name)
            .map_err(|e| format!("gethostname output write: {e}"))?;
        Ok(0)
    })();
    finish_guest_stdio(unicorn, result);
}

const WINDOWS_HOSTENT_BASE: u64 = 0xa00000000;

const WINDOWS_HOSTENT_SLOT_SIZE: u64 = 65536;

const MAX_WINDOWS_HOSTENT_SLOTS: u64 = 1024;

pub(in crate::x64) fn release_guest_hostent(
    unicorn: &mut Unicorn<'_, GuestState>,
    thread: u32,
) -> Result<(), String> {
    if let Some(address) = unicorn
        .get_data()
        .windows_hostent_buffers
        .get(&thread)
        .copied()
    {
        unicorn
            .mem_unmap(address, WINDOWS_HOSTENT_SLOT_SIZE)
            .map_err(|e| format!("hostent release: {e}"))?;
        unicorn
            .get_data_mut()
            .windows_hostent_buffers
            .remove(&thread);
    }
    Ok(())
}

pub(in crate::x64) fn serialize_guest_hostent(
    host: &aex_host_identity::resolver::Ipv4Host,
    base: u64,
) -> Result<Vec<u8>, String> {
    if host.name.is_empty()
        || host.addresses.is_empty()
        || host.aliases.len() > 256
        || host.addresses.len() > 256
    {
        return Err("gethostbyname invalid or excessive host record".into());
    }
    let strings = std::iter::once(&host.name).chain(host.aliases.iter());
    let mut length = 32
        + (host.aliases.len() + 1) * 8
        + (host.addresses.len() + 1) * 8
        + host.addresses.len() * 4;
    for name in strings {
        if name.len() >= 4096 || name.contains(&0) {
            return Err("gethostbyname invalid host record name".into());
        }
        length += name.len() + 1;
    }
    if length > WINDOWS_HOSTENT_SLOT_SIZE as usize
        || base.checked_add(WINDOWS_HOSTENT_SLOT_SIZE).is_none()
    {
        return Err("gethostbyname host record exceeds bounded storage".into());
    }
    let alias_table = 32;
    let address_table = alias_table + (host.aliases.len() + 1) * 8;
    let mut cursor = address_table + (host.addresses.len() + 1) * 8;
    let mut bytes = vec![0; length];
    bytes[8..16].copy_from_slice(&(base + alias_table as u64).to_le_bytes());
    bytes[16..18].copy_from_slice(&2u16.to_le_bytes());
    bytes[18..20].copy_from_slice(&4u16.to_le_bytes());
    bytes[24..32].copy_from_slice(&(base + address_table as u64).to_le_bytes());
    for (index, address) in host.addresses.iter().enumerate() {
        let slot = address_table + index * 8;
        bytes[slot..slot + 8].copy_from_slice(&(base + cursor as u64).to_le_bytes());
        bytes[cursor..cursor + 4].copy_from_slice(address);
        cursor += 4;
    }
    for (index, name) in std::iter::once(&host.name)
        .chain(host.aliases.iter())
        .enumerate()
    {
        let slot = if index == 0 {
            0
        } else {
            alias_table + (index - 1) * 8
        };
        bytes[slot..slot + 8].copy_from_slice(&(base + cursor as u64).to_le_bytes());
        bytes[cursor..cursor + name.len()].copy_from_slice(name);
        cursor += name.len() + 1;
    }
    Ok(bytes)
}

pub(in crate::x64) fn store_guest_hostent(
    unicorn: &mut Unicorn<'_, GuestState>,
    host: &aex_host_identity::resolver::Ipv4Host,
) -> Result<u64, String> {
    let thread = unicorn.get_data().current_windows_thread_id;
    let previous = unicorn
        .get_data()
        .windows_hostent_buffers
        .get(&thread)
        .copied();
    let address = match previous {
        Some(address) => address,
        None => (0..MAX_WINDOWS_HOSTENT_SLOTS)
            .map(|slot| WINDOWS_HOSTENT_BASE + slot * WINDOWS_HOSTENT_SLOT_SIZE)
            .find(|address| {
                !unicorn
                    .get_data()
                    .windows_hostent_buffers
                    .values()
                    .any(|used| used == address)
            })
            .ok_or("gethostbyname thread storage exhausted")?,
    };
    let bytes = serialize_guest_hostent(host, address)?;
    if previous.is_none() {
        unicorn
            .mem_map(address, WINDOWS_HOSTENT_SLOT_SIZE, Prot::READ)
            .map_err(|e| format!("hostent allocation: {e}"))?;
    } else if !guest_range_has_permission(unicorn, address, WINDOWS_HOSTENT_SLOT_SIZE, Prot::READ)?
    {
        return Err("gethostbyname borrowed storage is no longer readable".into());
    }
    // Host writes to its own borrowed read-only mapping. Guest writes and CRT
    // free are prohibited; the mapping is outside all CRT allocation ranges.
    if let Err(error) = unicorn.mem_write(address, &bytes) {
        if previous.is_none() {
            let _ = unicorn.mem_unmap(address, WINDOWS_HOSTENT_SLOT_SIZE);
        }
        return Err(format!("hostent record write: {error}"));
    }
    unicorn
        .get_data_mut()
        .windows_hostent_buffers
        .insert(thread, address);
    Ok(address)
}

pub(super) fn guest_gethostbyname(unicorn: &mut Unicorn<'_, GuestState>) -> Result<u64, String> {
    if unicorn.get_data().windows_socket_startups == 0 {
        unicorn.get_data_mut().windows_last_error = WINDOWS_WSANOTINITIALISED;
        return Ok(0);
    }
    let pointer = read_win64_import_argument(unicorn, 0)?;
    let mut name = if pointer == 0 {
        Vec::new()
    } else {
        read_crt_stdio_c_string(unicorn, pointer, 4096, "gethostbyname input")?
    };
    if name.is_empty() {
        name = aex_host_identity::current_hostname()?;
    }
    // Windows ANSI conversion beyond ASCII is not modeled by this resolver.
    if !name.is_ascii() {
        return Err("gethostbyname non-ASCII name conversion unsupported".into());
    }
    if std::str::from_utf8(&name)
        .ok()
        .and_then(|name| name.parse::<std::net::Ipv6Addr>().ok())
        .is_some()
    {
        unicorn.get_data_mut().windows_last_error = 11004; // WSANO_DATA: IPv4-only API
        return Ok(0);
    }
    match aex_host_identity::resolver::resolve_ipv4(&name) {
        Ok(host) => store_guest_hostent(unicorn, &host),
        Err(aex_host_identity::resolver::ResolveError::Winsock(error)) => {
            unicorn.get_data_mut().windows_last_error = error;
            Ok(0)
        }
        Err(aex_host_identity::resolver::ResolveError::Unsupported(error)) => Err(error),
    }
}
