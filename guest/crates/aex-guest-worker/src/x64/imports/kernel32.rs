//! Process and system information, diagnostics, and Windows exception imports.

use super::dispatch::LegacyWin64Import;
use super::helpers::{guest_range_has_permission, read_win64_import_argument};
use crate::x64::callbacks::{allocate_crt_region, read_crt_stdio_c_string};
use crate::x64::files::finish_guest_stdio;
use crate::x64::libraries::guest_module_from_address;
use crate::x64::types::GuestState;
use crate::x64::{
    ERROR_INVALID_HANDLE, ERROR_INVALID_PARAMETER, MAX_CRT_STRING_BYTES, MAX_PROCESS_PRNG_BYTES,
    PAGE_SIZE, Prot, RegisterX86, Unicorn, WINDOWS_KERNEL32_MODULE_TOKEN,
};

pub(super) fn emulate_windows_last_error(
    unicorn: &mut Unicorn<'_, GuestState>,
    operation: LegacyWin64Import,
) {
    let result = (|| -> Result<u64, String> {
        match operation {
            LegacyWin64Import::GetLastError => Ok(u64::from(unicorn.get_data().windows_last_error)),
            LegacyWin64Import::SetLastError => {
                unicorn.get_data_mut().windows_last_error =
                    read_win64_import_argument(unicorn, 0)? as u32;
                Ok(0)
            }
            LegacyWin64Import::FormatMessageA => emulate_format_message_a(unicorn),
            _ => Err("invalid last-error operation".into()),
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

fn emulate_format_message_a(unicorn: &mut Unicorn<'_, GuestState>) -> Result<u64, String> {
    const FORMAT_MESSAGE_ALLOCATE_BUFFER: u32 = 0x0000_0100;
    const FORMAT_MESSAGE_FROM_STRING: u32 = 0x0000_0400;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

    let flags = read_win64_import_argument(unicorn, 0)? as u32;
    let source = read_win64_import_argument(unicorn, 1)?;
    let message_id = read_win64_import_argument(unicorn, 2)? as u32;
    let buffer = read_win64_import_argument(unicorn, 4)?;
    let size = read_win64_import_argument(unicorn, 5)? as usize;

    if buffer == 0 {
        unicorn.get_data_mut().windows_last_error = ERROR_INSUFFICIENT_BUFFER;
        return Ok(0);
    }

    let message = if flags & FORMAT_MESSAGE_FROM_STRING != 0 {
        if source == 0 {
            return Ok(0);
        }
        read_crt_stdio_c_string(unicorn, source, 32768, "FormatMessageA source")?
    } else {
        format!("Windows error {message_id}.\r\n").into_bytes()
    };
    let allocate = flags & FORMAT_MESSAGE_ALLOCATE_BUFFER != 0;
    let capacity = if allocate { message.len() + 1 } else { size };
    let written = message.len().min(capacity.saturating_sub(1));
    if message.len() >= capacity {
        unicorn.get_data_mut().windows_last_error = ERROR_INSUFFICIENT_BUFFER;
        return Ok(0);
    }
    let output = if allocate {
        if !guest_range_has_permission(unicorn, buffer, 8, Prot::WRITE)? {
            return Err(format!(
                "FormatMessageA output pointer {buffer:#x} is not writable"
            ));
        }
        let pointer =
            allocate_crt_region(unicorn, capacity as u64).map_err(|error| error.to_string())?;
        unicorn
            .mem_write(buffer, &pointer.to_le_bytes())
            .map_err(|error| format!("FormatMessageA output pointer write failed: {error}"))?;
        pointer
    } else {
        buffer
    };
    if !guest_range_has_permission(unicorn, output, (written + 1) as u64, Prot::WRITE)? {
        return Err(format!("FormatMessageA output {output:#x} is not writable"));
    }
    let mut terminated = message;
    terminated.push(0);
    unicorn
        .mem_write(output, &terminated[..=written])
        .map_err(|error| format!("FormatMessageA output write failed: {error}"))?;
    Ok(written as u64)
}

pub(in crate::x64) fn emulate_set_thread_error_mode(unicorn: &mut Unicorn<'_, GuestState>) {
    const VALID_ERROR_MODE_FLAGS: u32 = 0x0000_8003;
    let result = (|| -> Result<bool, String> {
        let new_mode = read_win64_import_argument(unicorn, 0)? as u32;
        let old_mode_output = read_win64_import_argument(unicorn, 1)?;
        if new_mode & !VALID_ERROR_MODE_FLAGS != 0 {
            unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
            return Ok(false);
        }
        let old_mode = unicorn.get_data().windows_thread_error_mode;
        if old_mode_output != 0 {
            unicorn
                .mem_write(old_mode_output, &old_mode.to_le_bytes())
                .map_err(|error| {
                    format!(
                        "SetThreadErrorMode old-mode output {old_mode_output:#x} is not writable: {error}"
                    )
                })?;
        }
        unicorn.get_data_mut().windows_thread_error_mode = new_mode;
        Ok(true)
    })();
    match result {
        Ok(success) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, u64::from(success));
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

pub(in crate::x64) fn emulate_get_system_info(unicorn: &mut Unicorn<'_, GuestState>) {
    const PROCESSOR_ARCHITECTURE_AMD64: u16 = 9;
    const PROCESSOR_AMD_X8664: u32 = 8664;
    const WINDOWS_MAXIMUM_APPLICATION_ADDRESS: u64 = 0x0000_7fff_fffe_ffff;
    let result = read_win64_import_argument(unicorn, 0).and_then(|output| {
        if output == 0 {
            return Err("GetSystemInfo output pointer is null".to_string());
        }
        let mut info = [0u8; 48];
        info[0..2].copy_from_slice(&PROCESSOR_ARCHITECTURE_AMD64.to_le_bytes());
        info[4..8].copy_from_slice(&(PAGE_SIZE as u32).to_le_bytes());
        info[8..16].copy_from_slice(&0x1_0000u64.to_le_bytes());
        info[16..24].copy_from_slice(&WINDOWS_MAXIMUM_APPLICATION_ADDRESS.to_le_bytes());
        info[24..32].copy_from_slice(&1u64.to_le_bytes());
        info[32..36].copy_from_slice(&1u32.to_le_bytes());
        info[36..40].copy_from_slice(&PROCESSOR_AMD_X8664.to_le_bytes());
        info[40..44].copy_from_slice(&0x1_0000u32.to_le_bytes());
        info[44..46].copy_from_slice(&6u16.to_le_bytes());
        unicorn
            .mem_write(output, &info)
            .map_err(|error| format!("GetSystemInfo output {output:#x} is not writable: {error}"))
    });
    if let Err(error) = result {
        unicorn.get_data_mut().callback_error = Some(error);
    }
}

pub(in crate::x64) fn emulate_get_startup_info_w(unicorn: &mut Unicorn<'_, GuestState>) {
    const STARTUP_INFO_W_SIZE: usize = 104;
    let result = read_win64_import_argument(unicorn, 0).and_then(|output| {
        if output == 0 {
            return Err("GetStartupInfoW output pointer is null".into());
        }
        let output_end = output
            .checked_add(STARTUP_INFO_W_SIZE as u64 - 1)
            .ok_or_else(|| "GetStartupInfoW output range overflows".to_string())?;
        let regions = unicorn
            .mem_regions()
            .map_err(|error| format!("GetStartupInfoW memory-map query failed: {error}"))?;
        let mut cursor = output;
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
                        "GetStartupInfoW output {output:#x}..={output_end:#x} is not fully writable"
                    )
                })?;
            if region.end >= output_end {
                break;
            }
            cursor = region
                .end
                .checked_add(1)
                .ok_or_else(|| "GetStartupInfoW writable region overflows".to_string())?;
        }
        let mut startup_info = [0u8; STARTUP_INFO_W_SIZE];
        startup_info[..4].copy_from_slice(&(STARTUP_INFO_W_SIZE as u32).to_le_bytes());
        unicorn
            .mem_write(output, &startup_info)
            .map_err(|error| format!("GetStartupInfoW output {output:#x} is not writable: {error}"))
    });
    if let Err(error) = result {
        if unicorn.get_data().callback_error.is_none() {
            unicorn.get_data_mut().callback_error = Some(error);
        }
        let _ = unicorn.emu_stop();
    }
}

pub(in crate::x64) fn emulate_rtl_capture_context(unicorn: &mut Unicorn<'_, GuestState>) {
    const CONTEXT_SIZE: usize = 0x4d0;
    const CONTEXT_AMD64_FULL_WITH_SEGMENTS: u32 = 0x0010_000f;
    const INTEGER_REGISTERS: [(RegisterX86, usize); 16] = [
        (RegisterX86::RAX, 0x78),
        (RegisterX86::RCX, 0x80),
        (RegisterX86::RDX, 0x88),
        (RegisterX86::RBX, 0x90),
        (RegisterX86::RSP, 0x98),
        (RegisterX86::RBP, 0xa0),
        (RegisterX86::RSI, 0xa8),
        (RegisterX86::RDI, 0xb0),
        (RegisterX86::R8, 0xb8),
        (RegisterX86::R9, 0xc0),
        (RegisterX86::R10, 0xc8),
        (RegisterX86::R11, 0xd0),
        (RegisterX86::R12, 0xd8),
        (RegisterX86::R13, 0xe0),
        (RegisterX86::R14, 0xe8),
        (RegisterX86::R15, 0xf0),
    ];
    const SEGMENT_REGISTERS: [(RegisterX86, usize); 6] = [
        (RegisterX86::CS, 0x38),
        (RegisterX86::DS, 0x3a),
        (RegisterX86::ES, 0x3c),
        (RegisterX86::FS, 0x3e),
        (RegisterX86::GS, 0x40),
        (RegisterX86::SS, 0x42),
    ];
    const XMM_REGISTERS: [RegisterX86; 16] = [
        RegisterX86::XMM0,
        RegisterX86::XMM1,
        RegisterX86::XMM2,
        RegisterX86::XMM3,
        RegisterX86::XMM4,
        RegisterX86::XMM5,
        RegisterX86::XMM6,
        RegisterX86::XMM7,
        RegisterX86::XMM8,
        RegisterX86::XMM9,
        RegisterX86::XMM10,
        RegisterX86::XMM11,
        RegisterX86::XMM12,
        RegisterX86::XMM13,
        RegisterX86::XMM14,
        RegisterX86::XMM15,
    ];
    const X87_REGISTERS: [RegisterX86; 8] = [
        RegisterX86::ST0,
        RegisterX86::ST1,
        RegisterX86::ST2,
        RegisterX86::ST3,
        RegisterX86::ST4,
        RegisterX86::ST5,
        RegisterX86::ST6,
        RegisterX86::ST7,
    ];

    let result = (|| -> Result<(), String> {
        let output = read_win64_import_argument(unicorn, 0)?;
        if output == 0 {
            return Err("RtlCaptureContext output pointer is null".into());
        }
        let output_end = output
            .checked_add(CONTEXT_SIZE as u64 - 1)
            .ok_or_else(|| "RtlCaptureContext output range overflows".to_string())?;
        let regions = unicorn
            .mem_regions()
            .map_err(|error| format!("RtlCaptureContext memory-map query failed: {error}"))?;
        let mut cursor = output;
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
                        "RtlCaptureContext output {output:#x}..={output_end:#x} is not fully writable"
                    )
                })?;
            if region.end >= output_end {
                break;
            }
            cursor = region
                .end
                .checked_add(1)
                .ok_or_else(|| "RtlCaptureContext writable region overflows".to_string())?;
        }

        let rsp = unicorn
            .reg_read(RegisterX86::RSP)
            .map_err(|error| format!("RtlCaptureContext could not read RSP: {error}"))?;
        let caller_rsp = rsp
            .checked_add(8)
            .ok_or_else(|| "RtlCaptureContext caller RSP overflows".to_string())?;
        let mut return_address = [0u8; 8];
        unicorn
            .mem_read(rsp, &mut return_address)
            .map_err(|error| {
                format!("RtlCaptureContext return address is not readable: {error}")
            })?;

        let mut context = [0u8; CONTEXT_SIZE];
        context[0x30..0x34].copy_from_slice(&CONTEXT_AMD64_FULL_WITH_SEGMENTS.to_le_bytes());
        let mxcsr = unicorn
            .reg_read(RegisterX86::MXCSR)
            .map_err(|error| format!("RtlCaptureContext could not read MXCSR: {error}"))?
            as u32;
        context[0x34..0x38].copy_from_slice(&mxcsr.to_le_bytes());
        context[0x118..0x11c].copy_from_slice(&mxcsr.to_le_bytes());
        let fpcw = unicorn
            .reg_read(RegisterX86::FPCW)
            .map_err(|error| format!("RtlCaptureContext could not read FPCW: {error}"))?
            as u16;
        let fpsw = unicorn
            .reg_read(RegisterX86::FPSW)
            .map_err(|error| format!("RtlCaptureContext could not read FPSW: {error}"))?
            as u16;
        let full_fptag = unicorn
            .reg_read(RegisterX86::FPTAG)
            .map_err(|error| format!("RtlCaptureContext could not read FPTAG: {error}"))?
            as u16;
        let abridged_fptag = (0..8).fold(0u8, |tag, physical_index| {
            let full_tag = (full_fptag >> (physical_index * 2)) & 0x3;
            tag | u8::from(full_tag != 0x3) << physical_index
        });
        context[0x100..0x102].copy_from_slice(&fpcw.to_le_bytes());
        context[0x102..0x104].copy_from_slice(&fpsw.to_le_bytes());
        context[0x104] = abridged_fptag;
        for (register, offset) in [
            (RegisterX86::FOP, 0x106),
            (RegisterX86::FCS, 0x10c),
            (RegisterX86::FDS, 0x114),
        ] {
            let value = unicorn.reg_read(register).map_err(|error| {
                format!("RtlCaptureContext could not read {register:?}: {error}")
            })? as u16;
            context[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        }
        for (register, offset) in [(RegisterX86::FIP, 0x108), (RegisterX86::FDP, 0x110)] {
            let value = unicorn.reg_read(register).map_err(|error| {
                format!("RtlCaptureContext could not read {register:?}: {error}")
            })? as u32;
            context[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        context[0x11c..0x120].copy_from_slice(&0x0000_ffffu32.to_le_bytes());
        for (register, offset) in SEGMENT_REGISTERS {
            let value = unicorn.reg_read(register).map_err(|error| {
                format!("RtlCaptureContext could not read {register:?}: {error}")
            })? as u16;
            context[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        }
        let eflags = unicorn
            .reg_read(RegisterX86::EFLAGS)
            .map_err(|error| format!("RtlCaptureContext could not read EFLAGS: {error}"))?
            as u32;
        context[0x44..0x48].copy_from_slice(&eflags.to_le_bytes());
        for (register, offset) in INTEGER_REGISTERS {
            let value = if register == RegisterX86::RSP {
                caller_rsp
            } else {
                unicorn.reg_read(register).map_err(|error| {
                    format!("RtlCaptureContext could not read {register:?}: {error}")
                })?
            };
            context[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        context[0xf8..0x100].copy_from_slice(&return_address);
        for (logical_index, register) in X87_REGISTERS.into_iter().enumerate() {
            let value = unicorn.reg_read_long(register).map_err(|error| {
                format!("RtlCaptureContext could not read {register:?}: {error}")
            })?;
            let offset = 0x120 + logical_index * 16;
            context[offset..offset + 10].copy_from_slice(&value);
        }
        for (index, register) in XMM_REGISTERS.into_iter().enumerate() {
            let value = unicorn.reg_read_long(register).map_err(|error| {
                format!("RtlCaptureContext could not read {register:?}: {error}")
            })?;
            let offset = 0x1a0 + index * 16;
            context[offset..offset + 16].copy_from_slice(&value);
        }
        unicorn.mem_write(output, &context).map_err(|error| {
            format!("RtlCaptureContext output {output:#x} is not writable: {error}")
        })
    })();
    if let Err(error) = result {
        if unicorn.get_data().callback_error.is_none() {
            unicorn.get_data_mut().callback_error = Some(error);
        }
        let _ = unicorn.emu_stop();
    }
}

pub(super) fn emulate_output_debug_string_a(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<(), String> {
        let pointer = read_win64_import_argument(unicorn, 0)?;
        // With no debugger attached, Windows exposes no observable output to
        // the process.  Keep NULL and the empty string as harmless no-ops, and
        // validate every non-empty guest string without forwarding its bytes
        // to a host debugger, console, log, or file.
        if pointer == 0 {
            return Ok(());
        }

        let regions = unicorn
            .mem_regions()
            .map_err(|error| format!("OutputDebugStringA memory-map query failed: {error}"))?;
        let mut cursor = pointer;
        let mut remaining = MAX_CRT_STRING_BYTES
            .checked_add(1)
            .expect("debug string scan bound fits u64");
        while remaining != 0 {
            let region = regions
                .iter()
                .find(|region| {
                    region.begin <= cursor
                        && cursor <= region.end
                        && region.perms & Prot::READ.0 as u32 == Prot::READ.0 as u32
                })
                .ok_or_else(|| format!("OutputDebugStringA string at {cursor:#x} is unreadable"))?;
            let available = region
                .end
                .checked_sub(cursor)
                .and_then(|length| length.checked_add(1))
                .ok_or_else(|| "OutputDebugStringA readable range overflow".to_string())?;
            let chunk_length = available.min(remaining);
            let chunk_length_usize = usize::try_from(chunk_length)
                .map_err(|_| "OutputDebugStringA chunk length does not fit usize".to_string())?;
            let chunk = unicorn
                .mem_read_as_vec(cursor, chunk_length_usize)
                .map_err(|error| {
                    format!("OutputDebugStringA string at {cursor:#x} is unreadable: {error}")
                })?;
            if chunk.contains(&0) {
                return Ok(());
            }
            remaining -= chunk_length;
            cursor = cursor
                .checked_add(chunk_length)
                .ok_or_else(|| "OutputDebugStringA string address overflow".to_string())?;
        }
        Err(format!(
            "OutputDebugStringA string exceeds {MAX_CRT_STRING_BYTES} bytes without a terminator"
        ))
    })();
    if let Err(error) = result {
        if unicorn.get_data().callback_error.is_none() {
            unicorn.get_data_mut().callback_error = Some(error);
        }
        let _ = unicorn.emu_stop();
    }
}

pub(in crate::x64) fn emulate_get_command_line_a(unicorn: &mut Unicorn<'_, GuestState>) {
    let pointer = unicorn.get_data().windows_command_line_a;
    if pointer == 0 {
        if unicorn.get_data().callback_error.is_none() {
            unicorn.get_data_mut().callback_error =
                Some("GetCommandLineA process string is not initialized".into());
        }
        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
        let _ = unicorn.emu_stop();
        return;
    }
    let _ = unicorn.reg_write(RegisterX86::RAX, pointer);
}

pub(in crate::x64) fn emulate_get_command_line_w(unicorn: &mut Unicorn<'_, GuestState>) {
    let pointer = unicorn.get_data().windows_command_line_w;
    if pointer == 0 {
        if unicorn.get_data().callback_error.is_none() {
            unicorn.get_data_mut().callback_error =
                Some("GetCommandLineW process string is not initialized".into());
        }
        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
        let _ = unicorn.emu_stop();
        return;
    }
    let _ = unicorn.reg_write(RegisterX86::RAX, pointer);
}

pub(in crate::x64) fn emulate_process_prng(unicorn: &mut Unicorn<'_, GuestState>) {
    // ProcessPrng fills a guest buffer with process-scoped random bytes.
    // Use a deterministic process-local stream so calls receive distinct bytes
    // while render results remain reproducible across hosts.
    let result = (|| -> Result<(), String> {
        let buffer = read_win64_import_argument(unicorn, 0)?;
        let length = read_win64_import_argument(unicorn, 1)?;
        if length == 0 {
            return Ok(());
        }
        if buffer == 0 {
            return Err("ProcessPrng buffer pointer is null".to_string());
        }
        if length > MAX_PROCESS_PRNG_BYTES {
            return Err(format!(
                "ProcessPrng length {length} exceeds {MAX_PROCESS_PRNG_BYTES}"
            ));
        }
        let mut bytes = vec![0u8; length as usize];
        let state = &mut unicorn.get_data_mut().process_prng_state;
        for chunk in bytes.chunks_mut(8) {
            // SplitMix64 is compact, deterministic, and adequate for emulating
            // the independent seeds expected by CRT and container internals.
            *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut value = *state;
            value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            value ^= value >> 31;
            chunk.copy_from_slice(&value.to_le_bytes()[..chunk.len()]);
        }
        unicorn
            .mem_write(buffer, &bytes)
            .map_err(|error| format!("ProcessPrng buffer {buffer:#x} is not writable: {error}"))
    })();
    match result {
        Ok(()) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, 1);
        }
        Err(error) => {
            unicorn.get_data_mut().callback_error = Some(error);
            let _ = unicorn.reg_write(RegisterX86::RAX, 0);
        }
    }
}

pub(super) fn emulate_rtl_pc_to_file_header(unicorn: &mut Unicorn<'_, GuestState>) {
    let pc = read_win64_import_argument(unicorn, 0).unwrap_or_default();
    let output = read_win64_import_argument(unicorn, 1).unwrap_or_default();
    if output != 0 && !guest_range_has_permission(unicorn, output, 8, Prot::WRITE).unwrap_or(false)
    {
        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
        return;
    }
    let module = guest_module_from_address(unicorn.get_data(), pc)
        .or_else(|| (pc == WINDOWS_KERNEL32_MODULE_TOKEN).then_some(WINDOWS_KERNEL32_MODULE_TOKEN))
        .unwrap_or_default();
    if output != 0 && unicorn.mem_write(output, &module.to_le_bytes()).is_err() {
        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
        return;
    }
    let _ = unicorn.reg_write(RegisterX86::RAX, module);
}

pub(in crate::x64) fn emulate_raise_exception(unicorn: &mut Unicorn<'_, GuestState>) {
    const EXCEPTION_NONCONTINUABLE: u32 = 0x1;
    const EXCEPTION_MAXIMUM_PARAMETERS: u32 = 15;
    let result = (|| -> Result<String, String> {
        let code = read_win64_import_argument(unicorn, 0)? as u32;
        let flags = read_win64_import_argument(unicorn, 1)? as u32;
        let count = read_win64_import_argument(unicorn, 2)? as u32;
        let arguments = read_win64_import_argument(unicorn, 3)?;
        if flags & !EXCEPTION_NONCONTINUABLE != 0 {
            return Err(format!("RaiseException flags {flags:#x} are invalid"));
        }
        if count > EXCEPTION_MAXIMUM_PARAMETERS {
            return Err(format!(
                "RaiseException parameter count {count} exceeds {EXCEPTION_MAXIMUM_PARAMETERS}"
            ));
        }
        let byte_count = u64::from(count) * 8;
        if count != 0
            && (arguments == 0
                || !guest_range_has_permission(unicorn, arguments, byte_count, Prot::READ)?)
        {
            return Err(format!(
                "RaiseException parameter array {arguments:#x} is not fully readable for {count} entries"
            ));
        }
        let mut values = Vec::with_capacity(count as usize);
        for index in 0..count {
            let address = arguments + u64::from(index) * 8;
            let bytes = unicorn.mem_read_as_vec(address, 8).map_err(|error| {
                format!("RaiseException parameter {index} read failed: {error}")
            })?;
            values.push(u64::from_le_bytes(bytes.try_into().map_err(|_| {
                format!("RaiseException parameter {index} has the wrong size")
            })?));
        }
        let values = values
            .iter()
            .map(|value| format!("{value:#x}"))
            .collect::<Vec<_>>()
            .join(",");
        Ok(format!(
            "unhandled guest RaiseException code={code:#x} flags={flags:#x} parameters=[{values}]; x64 SEH dispatch is not modeled"
        ))
    })();
    let error = result.unwrap_or_else(|error| error);
    if unicorn.get_data().callback_error.is_none() {
        unicorn.get_data_mut().callback_error = Some(error);
    }
    let _ = unicorn.reg_write(RegisterX86::RAX, 0);
    let _ = unicorn.emu_stop();
}

pub(super) fn emulate_get_process_affinity_mask(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        let process = read_win64_import_argument(unicorn, 0)?;
        let process_output = read_win64_import_argument(unicorn, 1)?;
        let system_output = read_win64_import_argument(unicorn, 2)?;
        if process != u64::MAX {
            unicorn.get_data_mut().windows_last_error = ERROR_INVALID_HANDLE;
            return Ok(0);
        }
        for output in [process_output, system_output] {
            if output == 0 || !guest_range_has_permission(unicorn, output, 8, Prot::WRITE)? {
                unicorn.get_data_mut().windows_last_error = 998; // ERROR_NOACCESS
                return Ok(0);
            }
        }
        // Same single logical CPU and active mask as GetSystemInfo.
        for output in [process_output, system_output] {
            unicorn
                .mem_write(output, &1u64.to_le_bytes())
                .map_err(|e| e.to_string())?;
        }
        Ok(1)
    })();
    finish_guest_stdio(unicorn, result);
}

pub(super) fn emulate_get_version_ex_a(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        let output = read_win64_import_argument(unicorn, 0)?;
        if output == 0 || !guest_range_has_permission(unicorn, output, 4, Prot::READ)? {
            unicorn.get_data_mut().windows_last_error = 998; // ERROR_NOACCESS
            return Ok(0);
        }
        let mut size = [0; 4];
        unicorn
            .mem_read(output, &mut size)
            .map_err(|e| e.to_string())?;
        let size = u32::from_le_bytes(size);
        if size != 148 && size != 156 {
            unicorn.get_data_mut().windows_last_error = 87; // ERROR_INVALID_PARAMETER
            return Ok(0);
        }
        if !guest_range_has_permission(unicorn, output, u64::from(size), Prot::WRITE)? {
            unicorn.get_data_mut().windows_last_error = 998;
            return Ok(0);
        }
        // This guest process has no supportedOS activation-context manifest.
        // GetVersionEx therefore exposes the documented Windows 8 compatibility
        // view (6.2), not the macOS host version or a promise of API availability.
        // Add manifest-aware version selection if activation contexts are supported.
        let mut bytes = [0; 156];
        for (index, value) in [size, 6, 2, 9200, 2].into_iter().enumerate() {
            bytes[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        // Empty CSD string, no service pack or server suites, NT workstation.
        if size == 156 {
            bytes[154] = 1;
        }
        unicorn
            .mem_write(output, &bytes[..size as usize])
            .map_err(|e| e.to_string())?;
        Ok(1)
    })();
    finish_guest_stdio(unicorn, result);
}

pub(super) fn emulate_verify_version_info_a(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        let pointer = read_win64_import_argument(unicorn, 0)?;
        let types = read_win64_import_argument(unicorn, 1)? as u32;
        let mask = read_win64_import_argument(unicorn, 2)?;
        if pointer == 0 || !guest_range_has_permission(unicorn, pointer, 156, Prot::READ)? {
            unicorn.get_data_mut().windows_last_error = 998;
            return Ok(0);
        }
        let bytes = unicorn
            .mem_read_as_vec(pointer, 156)
            .map_err(|e| e.to_string())?;
        let dword = |offset| u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        let word =
            |offset| u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap()) as u32;
        if dword(0) != 156 || types == 0 || types & !0xff != 0 {
            unicorn.get_data_mut().windows_last_error = 87;
            return Ok(0);
        }
        let requested = [
            dword(8),
            dword(4),
            dword(12),
            dword(16),
            word(150),
            word(148),
            word(152),
            bytes[154] as u32,
        ];
        let current = [2, 6, 9200, 2, 0, 0, 0, 1];
        let condition = |field: usize| ((mask >> (field * 3)) & 7) as u32;
        for field in 0..8 {
            if types & (1 << field) != 0
                && !(if field == 6 { 6..=7 } else { 1..=5 }).contains(&condition(field))
            {
                unicorn.get_data_mut().windows_last_error = 87;
                return Ok(0);
            }
        }
        let compare = |a, b, op| match op {
            1 => a == b,
            2 => a > b,
            3 => a >= b,
            4 => a < b,
            5 => a <= b,
            _ => false,
        };
        let mut matches = true;
        for field in [2, 3, 7] {
            if types & (1 << field) != 0 {
                matches &= compare(current[field], requested[field], condition(field));
            }
        }
        if types & 0x40 != 0 {
            matches &= if condition(6) == 6 {
                requested[6] == 0
            } else {
                false
            };
        }
        let mut op = 1;
        for field in [1, 0, 5, 4] {
            if types & (1 << field) == 0 {
                continue;
            }
            if op == 1 {
                op = condition(field);
            }
            if current[field] != requested[field] {
                matches &= compare(current[field], requested[field], op);
                break;
            }
            // Equal components defer strict inequalities to the next component.
            let lower_selected = match field {
                1 => types & 0x31,
                0 => types & 0x30,
                5 => types & 0x10,
                _ => 0,
            };
            if lower_selected == 0 {
                matches &= compare(current[field], requested[field], op);
            }
        }
        if !matches {
            unicorn.get_data_mut().windows_last_error = 1150;
        }
        Ok(u64::from(matches))
    })();
    finish_guest_stdio(unicorn, result);
}

/// PF_* ids answered as present. The guest runs Unicorn's default x86-64
/// CPU model (Haswell) without a CPUID hook, so these follow what that model
/// executes under TCG and what x64 Windows always reports on it:
/// CMPXCHG8B (2), MMX (3), SSE (6), RDTSC (8), PAE (9), SSE2 (10), NX (12),
/// SSE3 (13), CMPXCHG16B (14), SSSE3 (36), SSE4.1 (37) and SSE4.2 (38).
///
/// AVX (39) and AVX2 (40) answer absent although CPUID advertises them: the
/// guest only emulates a bounded AVX subset, so a plug-in that checks first
/// should take its SSE path rather than run into an unemulated instruction.
/// PF_FASTFAIL_AVAILABLE (23) answers absent because the guest does not
/// service `int 0x29`; the MSVC CRT then reaches UnhandledExceptionFilter or
/// TerminateProcess, which fail as explicit unsupported imports.
const EMULATED_PROCESSOR_FEATURES: [u32; 12] = [2, 3, 6, 8, 9, 10, 12, 13, 14, 36, 37, 38];

pub(super) fn emulate_is_processor_feature_present(unicorn: &mut Unicorn<'_, GuestState>) {
    let feature = match unicorn.reg_read(RegisterX86::RCX) {
        Ok(value) => value as u32,
        Err(error) => {
            unicorn.get_data_mut().callback_error =
                Some(format!("read IsProcessorFeaturePresent feature: {error}"));
            let _ = unicorn.emu_stop();
            return;
        }
    };
    let present = u64::from(EMULATED_PROCESSOR_FEATURES.contains(&feature));
    if let Err(error) = unicorn.reg_write(RegisterX86::RAX, present) {
        unicorn.get_data_mut().callback_error =
            Some(format!("write IsProcessorFeaturePresent result: {error}"));
        let _ = unicorn.emu_stop();
    }
}
