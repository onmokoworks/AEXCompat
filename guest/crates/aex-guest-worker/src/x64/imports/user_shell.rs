//! User metrics and guest shell/path imports.

use super::helpers::{guest_range_has_permission, read_win64_import_argument};
use crate::x64::acl::acl_read;
use crate::x64::callbacks::read_crt_stdio_c_string;
use crate::x64::files::{finish_guest_stdio, guest_file_name};
use crate::x64::types::GuestState;
use crate::x64::{HRESULT_E_INVALIDARG, Prot, RegisterX86, Unicorn, WINDOWS_MAX_PATH_BYTES};

pub(super) fn emulate_sh_get_folder_path_a(unicorn: &mut Unicorn<'_, GuestState>) {
    const CSIDL_APPDATA: u32 = 0x1a;
    const CSIDL_COMMON_APPDATA: u32 = 0x23;
    const CSIDL_PROGRAM_FILES: u32 = 0x26;
    const SHGFP_TYPE_CURRENT: u32 = 0;
    const COMMON_APPDATA_PATH: &[u8] = b"C:\\ProgramData\0";
    const APPDATA_PATH: &[u8] = b"C:\\Users\\AEXCompat\\AppData\\Roaming\0";
    const PROGRAM_FILES_PATH: &[u8] = b"C:\\Program Files\0";

    let result = (|| {
        let hwnd = read_win64_import_argument(unicorn, 0).map_err(|_| HRESULT_E_INVALIDARG)?;
        let csidl =
            read_win64_import_argument(unicorn, 1).map_err(|_| HRESULT_E_INVALIDARG)? as u32;
        let token = read_win64_import_argument(unicorn, 2).map_err(|_| HRESULT_E_INVALIDARG)?;
        let flags =
            read_win64_import_argument(unicorn, 3).map_err(|_| HRESULT_E_INVALIDARG)? as u32;
        let output = read_win64_import_argument(unicorn, 4).map_err(|_| HRESULT_E_INVALIDARG)?;
        if hwnd != 0 || token != 0 || flags != SHGFP_TYPE_CURRENT || output == 0 {
            return Err(HRESULT_E_INVALIDARG);
        }
        let path = match csidl {
            CSIDL_APPDATA => APPDATA_PATH,
            CSIDL_COMMON_APPDATA => COMMON_APPDATA_PATH,
            CSIDL_PROGRAM_FILES => PROGRAM_FILES_PATH,
            _ => return Err(HRESULT_E_INVALIDARG),
        };
        if !guest_range_has_permission(unicorn, output, WINDOWS_MAX_PATH_BYTES, Prot::WRITE)
            .unwrap_or(false)
        {
            return Err(HRESULT_E_INVALIDARG);
        }
        unicorn
            .mem_write(output, path)
            .map_err(|_| HRESULT_E_INVALIDARG)?;
        if csidl == CSIDL_APPDATA {
            let name = guest_file_name("C:\\Users\\AEXCompat\\AppData\\Roaming")
                .map_err(|_| HRESULT_E_INVALIDARG)?;
            let files = &mut unicorn.get_data_mut().guest_files;
            files.record_directory_creation(&name);
            files.directories.insert(name);
        }
        Ok(0)
    })();
    let returned = result.unwrap_or_else(|error| error);
    let _ = unicorn.reg_write(RegisterX86::RAX, u64::from(returned));
}

pub(super) fn emulate_get_system_metrics(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        let index = read_win64_import_argument(unicorn, 0)? as u32 as i32;
        match index {
            // SM_REMOTESESSION: this emulated process is not associated with a
            // Windows Terminal Services client session. A host SSH connection
            // does not create a guest RDP session. Revisit with guest WTS support.
            0x1000 => Ok(0),
            _ => Err(format!(
                "unsupported GetSystemMetrics index: {index} ({:#x})",
                index as u32
            )),
        }
    })();
    finish_guest_stdio(unicorn, result);
}

pub(super) fn emulate_sh_get_special_folder_path_a(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        let output = read_win64_import_argument(unicorn, 1)?;
        let csidl = read_win64_import_argument(unicorn, 2)? as u32;
        let create = read_win64_import_argument(unicorn, 3)? as u32 != 0;
        // These are the same guest special-folder locations as SHGetFolderPathA.
        // User-profile folders require a configured guest profile first.
        let path: &[u8] = match csidl {
            0x23 => b"C:\\ProgramData\0",
            0x26 => b"C:\\Program Files\0",
            _ => {
                return Err(format!(
                    "SHGetSpecialFolderPathA unsupported CSIDL {csidl:#x}"
                ));
            }
        };
        if output == 0
            || !guest_range_has_permission(unicorn, output, WINDOWS_MAX_PATH_BYTES, Prot::WRITE)?
        {
            return Ok(0);
        }
        let name = guest_file_name(std::str::from_utf8(&path[..path.len() - 1]).unwrap())?;
        let files = &mut unicorn.get_data_mut().guest_files;
        if files.sources.contains_key(&name) {
            return Ok(0);
        }
        if !files.directory_exists(&name) {
            if !create {
                return Ok(0);
            }
            // Only the two fixed special-folder names above can enter this set.
            // Session-local directories never create or modify host files.
            files.record_directory_creation(&name);
            files.directories.insert(name);
        }
        unicorn.mem_write(output, path).map_err(|e| e.to_string())?;
        Ok(1)
    })();
    match result {
        Ok(value) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, value);
        }
        Err(error) => {
            if unicorn.get_data().callback_error.is_none() {
                unicorn.get_data_mut().callback_error = Some(error);
            }
            let _ = unicorn.emu_stop();
        }
    }
}

// The guest has no Windows shell/process-launch provider. Keep this a
// diagnostic gap rather than reporting a process that was never launched.
pub(super) fn describe_unavailable_shell_execute(
    unicorn: &mut Unicorn<'_, GuestState>,
) -> Result<u64, String> {
    let operation = read_win64_import_argument(unicorn, 1)?;
    let target = read_win64_import_argument(unicorn, 2)?;
    let parameters = read_win64_import_argument(unicorn, 3)?;
    let read = |address, label| -> Result<Vec<u8>, String> {
        if address == 0 {
            Ok(Vec::new())
        } else {
            read_crt_stdio_c_string(unicorn, address, 4096, label)
        }
    };
    let operation = read(operation, "ShellExecuteA operation")?;
    let target = read(target, "ShellExecuteA target")?;
    let parameters = read(parameters, "ShellExecuteA parameters")?;
    // Only resolve the ordinary executable-open case. Existing executable
    // targets, document associations, URLs and other verbs still need a shell.
    if (operation.is_empty() || operation.eq_ignore_ascii_case(b"open"))
        && target.is_ascii()
        && target.to_ascii_lowercase().ends_with(b".exe")
        && !target.contains(&b':')
        && !target.contains(&b'/')
        && !target.contains(&b'\\')
        && !target.contains(&b'"')
        && !target.contains(&b'*')
        && !target.contains(&b'?')
    {
        let found = unicorn.get_data().guest_files.sources.keys().any(|name| {
            name.rsplit('/')
                .next()
                .is_some_and(|leaf| leaf.as_bytes().eq_ignore_ascii_case(&target))
        });
        // Searching all mounted names is conservative: even a candidate outside
        // PATH remains a diagnostic gap until shell search/launch is available.
        if !found {
            unicorn.get_data_mut().windows_last_error = 2;
            return Ok(2); // SE_ERR_FNF, not an HINSTANCE success (>32).
        }
    }
    let stack = unicorn
        .reg_read(RegisterX86::RSP)
        .map_err(|e| e.to_string())?;
    let raw = acl_read(unicorn, stack, 8)?;
    let caller = u64::from_le_bytes(raw.try_into().unwrap());
    // Parameter contents may contain credentials. Only their length is recorded.
    Err(format!(
        "ShellExecuteA requires a Windows shell provider: operation={:?} target={:?} parameters_bytes={} return_address={caller:#x}",
        String::from_utf8_lossy(&operation),
        String::from_utf8_lossy(&target),
        parameters.len()
    ))
}
