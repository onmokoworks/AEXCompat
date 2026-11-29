//! Windows clocks and CRT calendar/time conversion.

use super::crt::set_guest_crt_errno;
use super::helpers::{guest_range_has_permission, read_win64_import_argument};
use crate::x64::acl::acl_read;
use crate::x64::callbacks::{MAX_POPUP_CHOICE_PAGES, POPUP_CHOICES_BASE};
use crate::x64::environment::guest_environment_value;
use crate::x64::files::finish_guest_stdio;
use crate::x64::types::GuestState;
use crate::x64::{PAGE_SIZE, Prot, RegisterX86, Unicorn};

pub(in crate::x64) fn emulate_get_system_time_as_file_time(unicorn: &mut Unicorn<'_, GuestState>) {
    // Use the current wall clock. A fixed historical date would invalidate
    // observations of expiration, licensing, and other time-dependent logic.
    let result = read_win64_import_argument(unicorn, 0).and_then(|output| {
        if output == 0 {
            return Err("GetSystemTimeAsFileTime output pointer is null".to_string());
        }
        if !guest_range_has_permission(unicorn, output, 8, Prot::WRITE)? {
            return Err("GetSystemTimeAsFileTime output is not writable".into());
        }
        let filetime = windows_filetime(std::time::SystemTime::now())?;
        unicorn
            .mem_write(output, &filetime.to_le_bytes())
            .map_err(|error| {
                format!("GetSystemTimeAsFileTime output {output:#x} is not writable: {error}")
            })
    });
    if let Err(error) = result {
        unicorn.get_data_mut().callback_error = Some(error);
    }
}

pub(in crate::x64) fn emulate_query_performance_counter(unicorn: &mut Unicorn<'_, GuestState>) {
    let origin = *unicorn
        .get_data_mut()
        .performance_counter_origin
        .get_or_insert_with(std::time::Instant::now);
    match i64::try_from(origin.elapsed().as_nanos() / 100) {
        Ok(value) => {
            emulate_query_performance_value(unicorn, "QueryPerformanceCounter", value as u64)
        }
        Err(_) => {
            unicorn.get_data_mut().callback_error = Some("performance counter overflow".into());
            let _ = unicorn.reg_write(RegisterX86::RAX, 0);
        }
    }
}

pub(in crate::x64) fn emulate_query_performance_frequency(unicorn: &mut Unicorn<'_, GuestState>) {
    // Monotonic host elapsed time is expressed in 100 ns ticks. Its epoch is
    // private to the guest engine and independent of wall-clock corrections.
    emulate_query_performance_value(unicorn, "QueryPerformanceFrequency", 10_000_000);
}

fn emulate_query_performance_value(
    unicorn: &mut Unicorn<'_, GuestState>,
    function: &str,
    value: u64,
) {
    let result = read_win64_import_argument(unicorn, 0).and_then(|output| {
        if output == 0 {
            return Err(format!("{function} output pointer is null"));
        }
        if !guest_range_has_permission(unicorn, output, 8, Prot::WRITE)? {
            return Err(format!("{function} output {output:#x} is not writable"));
        }
        unicorn
            .mem_write(output, &value.to_le_bytes())
            .map_err(|error| format!("{function} output {output:#x} is not writable: {error}"))
    });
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

pub(in crate::x64) fn windows_filetime(time: std::time::SystemTime) -> Result<u64, String> {
    const UNIX_EPOCH_FILETIME: u128 = 116_444_736_000_000_000;
    let ticks = match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => UNIX_EPOCH_FILETIME.checked_add(duration.as_nanos() / 100),
        Err(error) => UNIX_EPOCH_FILETIME.checked_sub(error.duration().as_nanos().div_ceil(100)),
    }
    .ok_or("wall clock is outside FILETIME range")?;
    u64::try_from(ticks).map_err(|_| "wall clock exceeds FILETIME range".into())
}

// UCRT __time64_t supports UTC dates from 1970 through the end of 3000.
pub(in crate::x64) fn crt_time64_seconds(time: std::time::SystemTime) -> i64 {
    time.duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs())
        .filter(|seconds| *seconds <= 32_535_215_999)
        .map_or(-1, |seconds| seconds as i64)
}

pub(super) fn emulate_crt_time64(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<i64, String> {
        let output = read_win64_import_argument(unicorn, 0)?;
        if output != 0 && !guest_range_has_permission(unicorn, output, 8, Prot::WRITE)? {
            return Err(format!("_time64 output {output:#x} is not writable"));
        }
        let seconds = crt_time64_seconds(std::time::SystemTime::now());
        if output != 0 {
            unicorn
                .mem_write(output, &seconds.to_le_bytes())
                .map_err(|error| format!("_time64 output write failed: {error}"))?;
        }
        Ok(seconds)
    })();
    match result {
        Ok(seconds) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, seconds as u64);
        }
        Err(error) => {
            if unicorn.get_data().callback_error.is_none() {
                unicorn.get_data_mut().callback_error = Some(error);
            }
            let _ = unicorn.emu_stop();
        }
    }
}

pub(super) fn emulate_crt_localtime64(
    unicorn: &mut Unicorn<'_, GuestState>,
    ctime: bool,
    asctime: bool,
) {
    let result = (|| -> Result<u64, String> {
        let input = read_win64_import_argument(unicorn, 0)?;
        let fields = if asctime {
            let bytes = acl_read(unicorn, input, 36)?;
            let mut fields = [0i32; 9];
            for (field, bytes) in fields.iter_mut().zip(bytes.chunks_exact(4)) {
                *field = i32::from_le_bytes(bytes.try_into().unwrap());
            }
            fields
        } else {
            if input == 0 || !guest_range_has_permission(unicorn, input, 8, Prot::READ)? {
                return Err("_localtime64 source is not readable".into());
            }
            let mut bytes = [0; 8];
            unicorn
                .mem_read(input, &mut bytes)
                .map_err(|e| e.to_string())?;
            let seconds = i64::from_le_bytes(bytes);
            // Windows _localtime64 documented UTC range through 3000-12-31.
            if !(0..=32_535_215_999).contains(&seconds) {
                set_guest_crt_errno(unicorn, 22)?;
                return Ok(0);
            }
            if guest_environment_value(unicorn.get_data(), b"TZ").is_some() {
                return Err("guest CRT TZ override conversion is not implemented".into());
            }
            aex_host_time::localtime_fields(seconds)?
        };
        let thread = unicorn.get_data().current_windows_thread_id;
        let address = if let Some(address) = unicorn.get_data().crt_tm_buffers.get(&thread) {
            *address
        } else {
            let count = unicorn.get_data().crt_tm_buffers.len() as u64;
            if count >= 4096 {
                return Err("CRT tm thread storage limit exceeded".into());
            }
            let address =
                POPUP_CHOICES_BASE + MAX_POPUP_CHOICE_PAGES * PAGE_SIZE + count * PAGE_SIZE;
            unicorn
                .mem_map(address, PAGE_SIZE, Prot::READ | Prot::WRITE)
                .map_err(|e| e.to_string())?;
            unicorn
                .get_data_mut()
                .crt_tm_buffers
                .insert(thread, address);
            address
        };
        if ctime {
            let text = format_crt_ctime(fields)?;
            let address = address + 64; // Separate narrow static buffer in the thread's CRT page.
            if !guest_range_has_permission(unicorn, address, text.len() as u64, Prot::WRITE)? {
                return Err("CRT ctime result storage is not writable".into());
            }
            unicorn
                .mem_write(address, text.as_bytes())
                .map_err(|e| e.to_string())?;
            return Ok(address);
        }
        if !guest_range_has_permission(unicorn, address, 36, Prot::WRITE)? {
            return Err("CRT tm result storage is not writable".into());
        }
        let bytes: Vec<u8> = fields.into_iter().flat_map(i32::to_le_bytes).collect();
        unicorn
            .mem_write(address, &bytes)
            .map_err(|e| e.to_string())?;
        Ok(address)
    })();
    finish_guest_stdio(unicorn, result);
}

pub(super) fn emulate_crt_ftime64(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        let output = read_win64_import_argument(unicorn, 0)?;
        // Only the fourteen field bytes are written; trailing ABI padding is untouched.
        if output == 0 || !guest_range_has_permission(unicorn, output, 14, Prot::WRITE)? {
            return Err(
                "_ftime64 output is not writable (invalid parameter handler is not implemented)"
                    .into(),
            );
        }
        if guest_environment_value(unicorn.get_data(), b"TZ").is_some() {
            return Err("guest CRT TZ override conversion is not implemented".into());
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| "_ftime64 host time is before the supported epoch")?;
        let seconds = i64::try_from(now.as_secs()).map_err(|_| "_ftime64 time overflow")?;
        if seconds > 32_535_215_999 {
            return Err("_ftime64 time exceeds supported range".into());
        }
        let (timezone, dstflag) = aex_host_time::timeb_zone(seconds)?;
        let mut bytes = [0; 14];
        bytes[..8].copy_from_slice(&seconds.to_le_bytes());
        bytes[8..10].copy_from_slice(&(now.subsec_millis() as u16).to_le_bytes());
        bytes[10..12].copy_from_slice(&timezone.to_le_bytes());
        bytes[12..14].copy_from_slice(&dstflag.to_le_bytes());
        unicorn
            .mem_write(output, &bytes)
            .map_err(|e| e.to_string())?;
        Ok(0) // void function; no CRT errno change on success.
    })();
    finish_guest_stdio(unicorn, result);
}

pub(in crate::x64) fn format_crt_ctime(fields: [i32; 9]) -> Result<String, String> {
    let [second, minute, hour, day, month, year, weekday, _, _] = fields;
    let weekdays = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    if !(0..7).contains(&weekday)
        || !(0..12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
        || !(0..=8099).contains(&year)
    {
        return Err("ctime calendar fields out of range".into());
    }
    Ok(format!(
        "{} {} {day:2} {hour:02}:{minute:02}:{second:02} {:04}\n\0",
        weekdays[weekday as usize],
        months[month as usize],
        year + 1900
    ))
}
