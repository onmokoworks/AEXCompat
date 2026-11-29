//! Character classification, encoding, locale mapping, and secure string operations.

use super::crt::set_guest_crt_errno;
use super::helpers::{guest_range_has_permission, read_win64_import_argument};
use crate::x64::files::finish_guest_stdio;
use crate::x64::types::GuestState;
use crate::x64::{ERROR_INVALID_PARAMETER, MAX_CRT_STRING_BYTES, Prot, RegisterX86, Unicorn};

// The guest CRT remains in its initial C locale; locale mutation is unsupported.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::x64) enum CrtAsciiClass {
    Alpha,
    Digit,
    Graph,
    Lower,
    Print,
    Punct,
    Upper,
    Xdigit,
}

impl CrtAsciiClass {
    pub(in crate::x64) fn contains(self, byte: u8) -> bool {
        match self {
            Self::Alpha => byte.is_ascii_alphabetic(),
            Self::Digit => byte.is_ascii_digit(),
            Self::Graph => byte.is_ascii_graphic(),
            Self::Lower => byte.is_ascii_lowercase(),
            Self::Print => byte.is_ascii_graphic() || byte == b' ',
            Self::Punct => byte.is_ascii_punctuation(),
            Self::Upper => byte.is_ascii_uppercase(),
            Self::Xdigit => byte.is_ascii_hexdigit(),
        }
    }
}

pub(super) fn emulate_wide_char_to_multi_byte(unicorn: &mut Unicorn<'_, GuestState>) {
    const CP_ACP: u32 = 0;
    const CP_OEMCP: u32 = 1;
    const CP_UTF8: u32 = 65_001;
    const WC_ERR_INVALID_CHARS: u32 = 0x80;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    const ERROR_NO_UNICODE_TRANSLATION: u32 = 1113;

    let result = (|| -> Result<(u64, Option<u32>), String> {
        let code_page = read_win64_import_argument(unicorn, 0)? as u32;
        let flags = read_win64_import_argument(unicorn, 1)? as u32;
        let source = read_win64_import_argument(unicorn, 2)?;
        let source_length = read_win64_import_argument(unicorn, 3)? as u32 as i32;
        let destination = read_win64_import_argument(unicorn, 4)?;
        let destination_length = read_win64_import_argument(unicorn, 5)? as u32 as i32;
        let default_character = read_win64_import_argument(unicorn, 6)?;
        let used_default_character = read_win64_import_argument(unicorn, 7)?;

        if !matches!(code_page, CP_ACP | CP_OEMCP | CP_UTF8)
            || (code_page == CP_UTF8 && flags & !WC_ERR_INVALID_CHARS != 0)
            || (code_page != CP_UTF8 && flags != 0)
            || (code_page == CP_UTF8 && (default_character != 0 || used_default_character != 0))
            || source == 0
            || source_length == 0
            || source_length < -1
            || destination_length < 0
        {
            return Ok((0, Some(ERROR_INVALID_PARAMETER)));
        }

        let include_terminator = source_length == -1;
        let mut units = Vec::new();
        if include_terminator {
            for index in 0..=(MAX_CRT_STRING_BYTES / 2) {
                let address = source
                    .checked_add(index * 2)
                    .ok_or_else(|| "WideCharToMultiByte source address overflow".to_string())?;
                let bytes = unicorn
                    .mem_read_as_vec(address, 2)
                    .map_err(|error| format!("WideCharToMultiByte source read failed: {error}"))?;
                let unit = u16::from_le_bytes([bytes[0], bytes[1]]);
                if unit == 0 {
                    break;
                }
                if index == MAX_CRT_STRING_BYTES / 2 {
                    return Err("WideCharToMultiByte source is unterminated".into());
                }
                units.push(unit);
            }
        } else if source_length > 0 {
            let byte_length = u64::try_from(source_length)
                .ok()
                .and_then(|length| length.checked_mul(2))
                .filter(|length| *length <= MAX_CRT_STRING_BYTES)
                .ok_or_else(|| "WideCharToMultiByte source is too large".to_string())?;
            let bytes = unicorn
                .mem_read_as_vec(source, byte_length as usize)
                .map_err(|error| format!("WideCharToMultiByte source read failed: {error}"))?;
            units.extend(
                bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]])),
            );
        } else {
            return Err("WideCharToMultiByte received invalid source length".into());
        }

        let mut unicode = String::new();
        for character in char::decode_utf16(units) {
            match character {
                Ok(character) => unicode.push(character),
                Err(_) if flags & WC_ERR_INVALID_CHARS == 0 => {
                    unicode.push(char::REPLACEMENT_CHARACTER)
                }
                Err(_) => return Ok((0, Some(ERROR_NO_UNICODE_TRANSLATION))),
            }
        }
        let (mut bytes, used_default) = if code_page == CP_UTF8 {
            (unicode.into_bytes(), false)
        } else {
            let default = if default_character == 0 {
                b'?'
            } else {
                let byte = unicorn
                    .mem_read_as_vec(default_character, 1)
                    .map_err(|error| {
                        format!("WideCharToMultiByte default character read failed: {error}")
                    })?[0];
                if byte >= 0x80 {
                    return Err(
                        "WideCharToMultiByte only supports a single-byte default character".into(),
                    );
                }
                byte
            };
            encode_shift_jis_with_default(&unicode, default)
        };
        if include_terminator {
            bytes.push(0);
        }
        let required = u32::try_from(bytes.len())
            .map_err(|_| "WideCharToMultiByte output length exceeds DWORD".to_string())?;
        if used_default_character != 0 {
            unicorn
                .mem_write(used_default_character, &[u8::from(used_default)])
                .map_err(|error| {
                    format!(
                        "WideCharToMultiByte used-default output {used_default_character:#x} is not writable: {error}"
                    )
                })?;
        }
        if destination_length == 0 {
            return Ok((u64::from(required), None));
        }
        if destination == 0 || destination_length < required as i32 {
            return Ok((0, Some(ERROR_INSUFFICIENT_BUFFER)));
        }
        unicorn.mem_write(destination, &bytes).map_err(|error| {
            format!("WideCharToMultiByte output {destination:#x} is not writable: {error}")
        })?;
        Ok((u64::from(required), None))
    })();

    match result {
        Ok((returned, error)) => {
            if let Some(error) = error {
                unicorn.get_data_mut().windows_last_error = error;
            }
            let _ = unicorn.reg_write(RegisterX86::RAX, returned);
        }
        Err(error) => {
            unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
            if unicorn.get_data().callback_error.is_none() {
                unicorn.get_data_mut().callback_error = Some(error);
            }
            let _ = unicorn.reg_write(RegisterX86::RAX, 0);
            let _ = unicorn.emu_stop();
        }
    }
}

pub(super) fn emulate_multi_byte_to_wide_char(unicorn: &mut Unicorn<'_, GuestState>) {
    use unicode_normalization::UnicodeNormalization;
    const CP_ACP: u32 = 0;
    const CP_SHIFT_JIS: u32 = 932;
    const CP_UTF8: u32 = 65_001;
    const MB_PRECOMPOSED: u32 = 0x01;
    const MB_COMPOSITE: u32 = 0x02;
    const MB_USEGLYPHCHARS: u32 = 0x04;
    const MB_ERR_INVALID_CHARS: u32 = 0x08;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    const ERROR_NO_UNICODE_TRANSLATION: u32 = 1113;

    let result = (|| -> Result<(u64, Option<u32>), String> {
        let code_page = read_win64_import_argument(unicorn, 0)? as u32;
        let flags = read_win64_import_argument(unicorn, 1)? as u32;
        let source = read_win64_import_argument(unicorn, 2)?;
        let source_length = read_win64_import_argument(unicorn, 3)? as u32 as i32;
        let destination = read_win64_import_argument(unicorn, 4)?;
        let destination_length = read_win64_import_argument(unicorn, 5)? as u32 as i32;

        let valid_flags = if code_page == CP_UTF8 {
            flags == 0 || flags == MB_ERR_INVALID_CHARS
        } else {
            flags & !(MB_PRECOMPOSED | MB_COMPOSITE | MB_USEGLYPHCHARS | MB_ERR_INVALID_CHARS) == 0
                && flags & (MB_PRECOMPOSED | MB_COMPOSITE) != (MB_PRECOMPOSED | MB_COMPOSITE)
        };
        if !matches!(code_page, CP_ACP | CP_SHIFT_JIS | CP_UTF8)
            || !valid_flags
            || source == 0
            || source_length == 0
            || source_length < -1
            || destination_length < 0
            || (destination_length > 0 && destination == 0)
            || (destination_length > 0 && destination == source)
        {
            return Ok((0, Some(ERROR_INVALID_PARAMETER)));
        }

        let include_terminator = source_length == -1;
        let bytes = if include_terminator {
            let mut bytes = Vec::new();
            for index in 0..=MAX_CRT_STRING_BYTES {
                let address = source
                    .checked_add(index)
                    .ok_or_else(|| "MultiByteToWideChar source address overflow".to_string())?;
                let byte = unicorn
                    .mem_read_as_vec(address, 1)
                    .map_err(|error| format!("MultiByteToWideChar source read failed: {error}"))?
                    [0];
                if byte == 0 {
                    break;
                }
                if index == MAX_CRT_STRING_BYTES {
                    return Err("MultiByteToWideChar source is unterminated".into());
                }
                bytes.push(byte);
            }
            bytes
        } else {
            let length = usize::try_from(source_length)
                .ok()
                .filter(|length| *length as u64 <= MAX_CRT_STRING_BYTES)
                .ok_or_else(|| "MultiByteToWideChar source is too large".to_string())?;
            unicorn
                .mem_read_as_vec(source, length)
                .map_err(|error| format!("MultiByteToWideChar source read failed: {error}"))?
        };

        let (unicode, malformed) = if code_page == CP_UTF8 {
            match std::str::from_utf8(&bytes) {
                Ok(text) => (text.to_owned(), false),
                Err(_) if flags & MB_ERR_INVALID_CHARS != 0 => {
                    return Ok((0, Some(ERROR_NO_UNICODE_TRANSLATION)));
                }
                Err(_) => (String::from_utf8_lossy(&bytes).into_owned(), true),
            }
        } else {
            let (decoded, malformed) = encoding_rs::SHIFT_JIS.decode_without_bom_handling(&bytes);
            if malformed && flags & MB_ERR_INVALID_CHARS != 0 {
                return Ok((0, Some(ERROR_NO_UNICODE_TRANSLATION)));
            }
            (decoded.into_owned(), malformed)
        };
        // With MB_ERR_INVALID_CHARS clear, Windows replaces malformed input.
        // `encoding_rs` and `from_utf8_lossy` deterministically use U+FFFD.
        let _ = malformed;
        let mut units = if flags & MB_COMPOSITE != 0 {
            unicode
                .nfd()
                .collect::<String>()
                .encode_utf16()
                .collect::<Vec<_>>()
        } else {
            unicode.encode_utf16().collect::<Vec<_>>()
        };
        if include_terminator {
            units.push(0);
        }
        let required = u32::try_from(units.len())
            .map_err(|_| "MultiByteToWideChar output length exceeds DWORD".to_string())?;
        if destination_length == 0 {
            return Ok((u64::from(required), None));
        }
        if destination_length < required as i32 {
            return Ok((0, Some(ERROR_INSUFFICIENT_BUFFER)));
        }

        let output_size = units
            .len()
            .checked_mul(2)
            .ok_or_else(|| "MultiByteToWideChar output byte length overflows".to_string())?;
        let source_size = bytes.len() + usize::from(include_terminator);
        let source_end = match source.checked_add(source_size as u64) {
            Some(end) => end,
            None => return Ok((0, Some(ERROR_INVALID_PARAMETER))),
        };
        let output_end_exclusive = match destination.checked_add(output_size as u64) {
            Some(end) => end,
            None => return Ok((0, Some(ERROR_INVALID_PARAMETER))),
        };
        if source < output_end_exclusive && destination < source_end {
            return Ok((0, Some(ERROR_INVALID_PARAMETER)));
        }
        if output_size != 0 {
            let output_end = destination
                .checked_add(output_size as u64 - 1)
                .ok_or_else(|| "MultiByteToWideChar output range overflows".to_string())?;
            let regions = unicorn
                .mem_regions()
                .map_err(|error| format!("MultiByteToWideChar memory-map query failed: {error}"))?;
            let mut cursor = destination;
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
                            "MultiByteToWideChar output {destination:#x}..={output_end:#x} is not fully writable"
                        )
                    })?;
                if region.end >= output_end {
                    break;
                }
                cursor = region
                    .end
                    .checked_add(1)
                    .ok_or_else(|| "MultiByteToWideChar writable region overflows".to_string())?;
            }
        }
        let output = units
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        unicorn.mem_write(destination, &output).map_err(|error| {
            format!("MultiByteToWideChar output {destination:#x} is not writable: {error}")
        })?;
        Ok((u64::from(required), None))
    })();

    match result {
        Ok((returned, error)) => {
            if let Some(error) = error {
                unicorn.get_data_mut().windows_last_error = error;
            }
            let _ = unicorn.reg_write(RegisterX86::RAX, returned);
        }
        Err(error) => {
            unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
            if unicorn.get_data().callback_error.is_none() {
                unicorn.get_data_mut().callback_error = Some(error);
            }
            let _ = unicorn.reg_write(RegisterX86::RAX, 0);
            let _ = unicorn.emu_stop();
        }
    }
}

pub(super) fn emulate_get_string_type_w(unicorn: &mut Unicorn<'_, GuestState>) {
    const CT_CTYPE1: u32 = 1;
    const CT_CTYPE2: u32 = 2;
    const CT_CTYPE3: u32 = 3;

    let result = (|| -> Result<(u64, Option<u32>), String> {
        let info_type = read_win64_import_argument(unicorn, 0)? as u32;
        let source = read_win64_import_argument(unicorn, 1)?;
        let source_length = read_win64_import_argument(unicorn, 2)? as u32 as i32;
        let destination = read_win64_import_argument(unicorn, 3)?;
        if !matches!(info_type, CT_CTYPE1 | CT_CTYPE2 | CT_CTYPE3)
            || source == 0
            || destination == 0
            || source_length == 0
        {
            return Ok((0, Some(ERROR_INVALID_PARAMETER)));
        }

        let mut units = Vec::new();
        if source_length < 0 {
            for index in 0..=(MAX_CRT_STRING_BYTES / 2) {
                let address = source
                    .checked_add(index * 2)
                    .ok_or_else(|| "GetStringTypeW source address overflow".to_string())?;
                let bytes = unicorn
                    .mem_read_as_vec(address, 2)
                    .map_err(|error| format!("GetStringTypeW source read failed: {error}"))?;
                let unit = u16::from_le_bytes([bytes[0], bytes[1]]);
                units.push(unit);
                if unit == 0 {
                    break;
                }
                if index == MAX_CRT_STRING_BYTES / 2 {
                    return Err("GetStringTypeW source is unterminated".into());
                }
            }
        } else {
            let byte_length = u64::try_from(source_length)
                .ok()
                .and_then(|length| length.checked_mul(2))
                .filter(|length| *length <= MAX_CRT_STRING_BYTES)
                .ok_or_else(|| "GetStringTypeW source is too large".to_string())?;
            let bytes = unicorn
                .mem_read_as_vec(source, byte_length as usize)
                .map_err(|error| format!("GetStringTypeW source read failed: {error}"))?;
            units.extend(
                bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]])),
            );
        }

        let output_size = units
            .len()
            .checked_mul(2)
            .ok_or_else(|| "GetStringTypeW output byte length overflows".to_string())?;
        let source_end = source
            .checked_add(output_size as u64 - 1)
            .ok_or_else(|| "GetStringTypeW source range overflows".to_string())?;
        let output_end = destination
            .checked_add(output_size as u64 - 1)
            .ok_or_else(|| "GetStringTypeW output range overflows".to_string())?;
        if source <= output_end && destination <= source_end {
            return Ok((0, Some(ERROR_INVALID_PARAMETER)));
        }
        let regions = unicorn
            .mem_regions()
            .map_err(|error| format!("GetStringTypeW memory-map query failed: {error}"))?;
        let mut cursor = destination;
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
                        "GetStringTypeW output {destination:#x}..={output_end:#x} is not fully writable"
                    )
                })?;
            if region.end >= output_end {
                break;
            }
            cursor = region
                .end
                .checked_add(1)
                .ok_or_else(|| "GetStringTypeW writable region overflows".to_string())?;
        }

        let output = units
            .into_iter()
            .flat_map(|unit| classify_utf16_unit(info_type, unit).to_le_bytes())
            .collect::<Vec<_>>();
        unicorn.mem_write(destination, &output).map_err(|error| {
            format!("GetStringTypeW output {destination:#x} is not writable: {error}")
        })?;
        Ok((1, None))
    })();

    match result {
        Ok((returned, error)) => {
            if let Some(error) = error {
                unicorn.get_data_mut().windows_last_error = error;
            }
            let _ = unicorn.reg_write(RegisterX86::RAX, returned);
        }
        Err(error) => {
            unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
            if unicorn.get_data().callback_error.is_none() {
                unicorn.get_data_mut().callback_error = Some(error);
            }
            let _ = unicorn.reg_write(RegisterX86::RAX, 0);
            let _ = unicorn.emu_stop();
        }
    }
}

pub(super) fn emulate_lc_map_string_w(unicorn: &mut Unicorn<'_, GuestState>) {
    const LCMAP_LOWERCASE: u32 = 0x0000_0100;
    const LCMAP_UPPERCASE: u32 = 0x0000_0200;
    const LCMAP_SORTKEY: u32 = 0x0000_0400;
    const LCMAP_LINGUISTIC_CASING: u32 = 0x0100_0000;
    const NORM_IGNORECASE: u32 = 0x0000_0001;
    const NORM_IGNOREKANATYPE: u32 = 0x0001_0000;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    const ERROR_INVALID_FLAGS: u32 = 1004;

    let result = (|| -> Result<(u64, Option<u32>), String> {
        let locale = read_win64_import_argument(unicorn, 0)? as u32;
        let flags = read_win64_import_argument(unicorn, 1)? as u32;
        let source = read_win64_import_argument(unicorn, 2)?;
        let source_length = read_win64_import_argument(unicorn, 3)? as u32 as i32;
        let destination = read_win64_import_argument(unicorn, 4)?;
        let destination_length = read_win64_import_argument(unicorn, 5)? as u32 as i32;

        // Keep the locale contract intentionally small and deterministic. The
        // pseudo-default LCIDs use the same invariant Unicode policy as 0x007f;
        // 0x0411 is admitted for the worker's CP932/Japanese execution path.
        if !matches!(locale, 0 | 0x0400 | 0x0800 | 0x007f | 0x0409 | 0x0411)
            || source == 0
            || source_length == 0
            || destination_length < 0
            || (destination_length != 0 && destination == 0)
        {
            return Ok((0, Some(ERROR_INVALID_PARAMETER)));
        }

        let case_flags = flags & (LCMAP_LOWERCASE | LCMAP_UPPERCASE);
        let is_sort_key = flags & LCMAP_SORTKEY != 0;
        let valid_flags = if is_sort_key {
            LCMAP_SORTKEY | NORM_IGNORECASE | NORM_IGNOREKANATYPE
        } else {
            LCMAP_LOWERCASE | LCMAP_UPPERCASE | LCMAP_LINGUISTIC_CASING
        };
        if flags == 0
            || flags & !valid_flags != 0
            || (!is_sort_key && !matches!(case_flags, LCMAP_LOWERCASE | LCMAP_UPPERCASE))
            || (is_sort_key && case_flags != 0)
        {
            return Ok((0, Some(ERROR_INVALID_FLAGS)));
        }

        let mut source_units = Vec::new();
        if source_length < 0 {
            for index in 0..=(MAX_CRT_STRING_BYTES / 2) {
                let address = source
                    .checked_add(index * 2)
                    .ok_or_else(|| "LCMapStringW source address overflow".to_string())?;
                let bytes = unicorn
                    .mem_read_as_vec(address, 2)
                    .map_err(|error| format!("LCMapStringW source read failed: {error}"))?;
                let unit = u16::from_le_bytes([bytes[0], bytes[1]]);
                source_units.push(unit);
                if unit == 0 {
                    break;
                }
                if index == MAX_CRT_STRING_BYTES / 2 {
                    return Err("LCMapStringW source is unterminated".into());
                }
            }
        } else {
            let byte_length = u64::try_from(source_length)
                .ok()
                .and_then(|length| length.checked_mul(2))
                .filter(|length| *length <= MAX_CRT_STRING_BYTES)
                .ok_or_else(|| "LCMapStringW source is too large".to_string())?;
            let bytes = unicorn
                .mem_read_as_vec(source, byte_length as usize)
                .map_err(|error| format!("LCMapStringW source read failed: {error}"))?;
            source_units.extend(
                bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]])),
            );
        }

        let mapping_source = if is_sort_key && source_length < 0 {
            &source_units[..source_units.len().saturating_sub(1)]
        } else {
            &source_units
        };
        let output = if is_sort_key {
            let mut key = make_lcmap_sort_key(locale, flags, mapping_source)?;
            // LCMapStringW's LCMAP_SORTKEY result is an opaque byte sequence
            // terminated by one NUL byte; cchDest and the return are byte counts.
            key.push(0);
            key
        } else {
            map_utf16_case_units(
                mapping_source,
                case_flags,
                flags & LCMAP_LINGUISTIC_CASING != 0,
                locale,
            )
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
        };
        let required = if is_sort_key {
            output.len()
        } else {
            output.len() / 2
        };
        let required = u32::try_from(required)
            .map_err(|_| "LCMapStringW output length exceeds INT".to_string())?;
        if destination_length == 0 {
            return Ok((u64::from(required), None));
        }
        if (destination_length as u32) < required {
            return Ok((0, Some(ERROR_INSUFFICIENT_BUFFER)));
        }

        let source_bytes = source_units
            .len()
            .checked_mul(2)
            .ok_or_else(|| "LCMapStringW source range overflows".to_string())?;
        if !output.is_empty() {
            let source_end = source
                .checked_add(source_bytes as u64 - 1)
                .ok_or_else(|| "LCMapStringW source range overflows".to_string())?;
            let output_end = destination
                .checked_add(output.len() as u64 - 1)
                .ok_or_else(|| "LCMapStringW output range overflows".to_string())?;
            let overlaps = source <= output_end && destination <= source_end;
            let exact_in_place_case_map = !is_sort_key && source == destination;
            if overlaps && !exact_in_place_case_map {
                return Ok((0, Some(ERROR_INVALID_FLAGS)));
            }
            let regions = unicorn
                .mem_regions()
                .map_err(|error| format!("LCMapStringW memory-map query failed: {error}"))?;
            let mut cursor = destination;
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
                            "LCMapStringW output {destination:#x}..={output_end:#x} is not fully writable"
                        )
                    })?;
                if region.end >= output_end {
                    break;
                }
                cursor = region
                    .end
                    .checked_add(1)
                    .ok_or_else(|| "LCMapStringW writable region overflows".to_string())?;
            }
        }
        unicorn.mem_write(destination, &output).map_err(|error| {
            format!("LCMapStringW output {destination:#x} is not writable: {error}")
        })?;
        Ok((u64::from(required), None))
    })();

    match result {
        Ok((returned, error)) => {
            if let Some(error) = error {
                unicorn.get_data_mut().windows_last_error = error;
            }
            let _ = unicorn.reg_write(RegisterX86::RAX, returned);
        }
        Err(error) => {
            unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
            if unicorn.get_data().callback_error.is_none() {
                unicorn.get_data_mut().callback_error = Some(error);
            }
            let _ = unicorn.reg_write(RegisterX86::RAX, 0);
            let _ = unicorn.emu_stop();
        }
    }
}

fn make_lcmap_sort_key(locale: u32, flags: u32, units: &[u16]) -> Result<Vec<u8>, String> {
    use icu_collator::{
        Collator,
        options::{CollatorOptions, Strength},
    };

    const NORM_IGNORECASE: u32 = 0x0000_0001;
    const NORM_IGNOREKANATYPE: u32 = 0x0001_0000;
    let preferences = match locale {
        0x0409 => icu_locale_core::locale!("en-US").into(),
        0x0411 => icu_locale_core::locale!("ja-JP").into(),
        _ => icu_locale_core::locale!("und").into(),
    };
    let mut options = CollatorOptions::default();
    // Identical strength preserves case, kana type, and width by default.
    // Ignore flags are implemented as isolated input transformations below so
    // asking to ignore one distinction cannot erase the others.
    options.strength = Some(Strength::Identical);
    let collator = Collator::try_new(preferences, options)
        .map_err(|error| format!("LCMapStringW could not load pinned collation data: {error}"))?;
    let mut key = Vec::new();
    let mut key_units = if flags & NORM_IGNORECASE != 0 {
        fold_utf16_case_preserving_surrogates(units)
    } else {
        units.to_vec()
    };
    if flags & NORM_IGNOREKANATYPE != 0 {
        key_units = ignore_fullwidth_katakana_type(&key_units);
    }
    collator
        .write_sort_key_utf16_to(&key_units, &mut key)
        .map_err(|error| format!("LCMapStringW could not construct sort key: {error:?}"))?;
    // ICU compares every ill-formed UTF-16 unit as U+FFFD. At Identical
    // strength WinNLS still needs distinct malformed code-unit sequences, so
    // retain a deterministic tie-break suffix only when such units occur.
    let has_malformed = char::decode_utf16(key_units.iter().copied()).any(|unit| unit.is_err());
    if has_malformed {
        key.push(0xff);
        // Encode the full transformed unit sequence, not merely the malformed
        // values. This retains their positions relative to valid U+FFFD units:
        // [D800, FFFD] and [FFFD, D800] must not collapse to one key.
        for unit in key_units {
            key.extend([
                ((unit >> 12) as u8) + 2,
                (((unit >> 8) & 0xf) as u8) + 2,
                (((unit >> 4) & 0xf) as u8) + 2,
                ((unit & 0xf) as u8) + 2,
            ]);
        }
    }
    Ok(key)
}

fn fold_utf16_case_preserving_surrogates(units: &[u16]) -> Vec<u16> {
    let mapper = icu_casemap::CaseMapper::new();
    let mut output = Vec::with_capacity(units.len());
    for decoded in char::decode_utf16(units.iter().copied()) {
        match decoded {
            Ok(character) => {
                let scalar = character.to_string();
                output.extend(mapper.fold_string(&scalar).encode_utf16());
            }
            Err(error) => output.push(error.unpaired_surrogate()),
        }
    }
    output
}

fn ignore_fullwidth_katakana_type(units: &[u16]) -> Vec<u16> {
    let mut output = Vec::with_capacity(units.len());
    for decoded in char::decode_utf16(units.iter().copied()) {
        match decoded {
            Ok(character) => match u32::from(character) {
                code @ 0x30a1..=0x30f6 => output.push((code - 0x60) as u16),
                0x30f7..=0x30fa => {
                    // Voiced WA/WI/WE/WO have no precomposed hiragana forms.
                    output.push((0x308f + (u32::from(character) - 0x30f7)) as u16);
                    output.push(0x3099);
                }
                0x30fd => output.push(0x309d),
                0x30fe => output.push(0x309e),
                _ => {
                    let mut encoded = [0; 2];
                    output.extend_from_slice(character.encode_utf16(&mut encoded));
                }
            },
            Err(error) => output.push(error.unpaired_surrogate()),
        }
    }
    output
}

fn map_utf16_case_units(
    units: &[u16],
    case_flag: u32,
    linguistic_casing: bool,
    locale: u32,
) -> Vec<u16> {
    use icu_casemap::CaseMapper;

    const LCMAP_LOWERCASE: u32 = 0x0000_0100;
    let mut output = Vec::with_capacity(units.len());
    let mapper = CaseMapper::new();
    let language = match locale {
        0x0409 => icu_locale_core::langid!("en"),
        0x0411 => icu_locale_core::langid!("ja"),
        _ => icu_locale_core::langid!("und"),
    };
    for decoded in char::decode_utf16(units.iter().copied()) {
        match decoded {
            Ok(character) if linguistic_casing => {
                // WinNLS casing remains context-insensitive even when the
                // linguistic table is selected. Map one scalar at a time so a
                // Greek sigma never observes its neighbors, while retaining
                // full per-scalar expansions such as sharp-s -> "SS".
                let scalar = character.to_string();
                let mapped = if case_flag == LCMAP_LOWERCASE {
                    mapper.lowercase_to_string(&scalar, &language)
                } else {
                    mapper.uppercase_to_string(&scalar, &language)
                };
                output.extend(mapped.encode_utf16());
            }
            Ok(character) => {
                let mapped = if case_flag == LCMAP_LOWERCASE {
                    mapper.simple_lowercase(character)
                } else {
                    mapper.simple_uppercase(character)
                };
                let mut encoded = [0; 2];
                output.extend_from_slice(mapped.encode_utf16(&mut encoded));
            }
            Err(error) => output.push(error.unpaired_surrogate()),
        }
    }
    output
}

// These predicates intentionally use versioned Unicode data crates rather than
// the host locale. Windows exposes classifications per UTF-16 code unit, so
// surrogate halves remain visible and receive only their documented C3 flags.
fn classify_utf16_unit(info_type: u32, unit: u16) -> u16 {
    use unicode_bidi::BidiClass;
    use unicode_general_category::{GeneralCategory, get_general_category};
    use unicode_script::{Script, UnicodeScript};
    use unicode_width::UnicodeWidthChar;

    const C1_UPPER: u16 = 0x0001;
    const C1_LOWER: u16 = 0x0002;
    const C1_DIGIT: u16 = 0x0004;
    const C1_SPACE: u16 = 0x0008;
    const C1_PUNCT: u16 = 0x0010;
    const C1_CNTRL: u16 = 0x0020;
    const C1_BLANK: u16 = 0x0040;
    const C1_XDIGIT: u16 = 0x0080;
    const C1_ALPHA: u16 = 0x0100;
    const C1_DEFINED: u16 = 0x0200;
    const C2_LEFTTORIGHT: u16 = 0x0001;
    const C2_RIGHTTOLEFT: u16 = 0x0002;
    const C2_EUROPENUMBER: u16 = 0x0003;
    const C2_EUROPESEPARATOR: u16 = 0x0004;
    const C2_EUROPETERMINATOR: u16 = 0x0005;
    const C2_ARABICNUMBER: u16 = 0x0006;
    const C2_COMMONSEPARATOR: u16 = 0x0007;
    const C2_BLOCKSEPARATOR: u16 = 0x0008;
    const C2_SEGMENTSEPARATOR: u16 = 0x0009;
    const C2_WHITESPACE: u16 = 0x000a;
    const C2_OTHERNEUTRAL: u16 = 0x000b;
    const C3_NONSPACING: u16 = 0x0001;
    const C3_DIACRITIC: u16 = 0x0002;
    const C3_VOWELMARK: u16 = 0x0004;
    const C3_SYMBOL: u16 = 0x0008;
    const C3_KATAKANA: u16 = 0x0010;
    const C3_HIRAGANA: u16 = 0x0020;
    const C3_HALFWIDTH: u16 = 0x0040;
    const C3_FULLWIDTH: u16 = 0x0080;
    const C3_IDEOGRAPH: u16 = 0x0100;
    const C3_KASHIDA: u16 = 0x0200;
    const C3_LEXICAL: u16 = 0x0400;
    const C3_HIGHSURROGATE: u16 = 0x0800;
    const C3_LOWSURROGATE: u16 = 0x1000;
    const C3_ALPHA: u16 = 0x8000;

    if info_type == 3 {
        if (0xd800..=0xdbff).contains(&unit) {
            return C3_HIGHSURROGATE;
        }
        if (0xdc00..=0xdfff).contains(&unit) {
            return C3_LOWSURROGATE;
        }
    }
    let Some(character) = char::from_u32(u32::from(unit)) else {
        return 0;
    };
    let code = u32::from(character);
    let category = get_general_category(character);
    let is_punctuation = matches!(
        category,
        GeneralCategory::ConnectorPunctuation
            | GeneralCategory::DashPunctuation
            | GeneralCategory::OpenPunctuation
            | GeneralCategory::ClosePunctuation
            | GeneralCategory::InitialPunctuation
            | GeneralCategory::FinalPunctuation
            | GeneralCategory::OtherPunctuation
    );
    let is_symbol = matches!(
        category,
        GeneralCategory::MathSymbol
            | GeneralCategory::CurrencySymbol
            | GeneralCategory::ModifierSymbol
            | GeneralCategory::OtherSymbol
    );
    match info_type {
        1 => {
            let mut flags = 0;
            if character.is_uppercase() {
                flags |= C1_UPPER;
            }
            if character.is_lowercase() {
                flags |= C1_LOWER;
            }
            if category == GeneralCategory::DecimalNumber {
                flags |= C1_DIGIT;
            }
            if character.is_whitespace() {
                flags |= C1_SPACE;
            }
            if category == GeneralCategory::Control {
                flags |= C1_CNTRL;
            }
            if character == '\t' || category == GeneralCategory::SpaceSeparator {
                flags |= C1_BLANK;
            }
            if character.is_ascii_hexdigit() {
                flags |= C1_XDIGIT;
            }
            if character.is_alphabetic() {
                flags |= C1_ALPHA;
            }
            if is_punctuation || is_symbol {
                flags |= C1_PUNCT;
            }
            // C1_DEFINED is the fallback for an assigned character that has no
            // more specific CTYPE1 attribute; it is not an all-assigned bit.
            if flags == 0 && category != GeneralCategory::Unassigned {
                flags = C1_DEFINED;
            }
            flags
        }
        2 => match unicode_bidi::bidi_class(character) {
            BidiClass::L => C2_LEFTTORIGHT,
            BidiClass::R | BidiClass::AL => C2_RIGHTTOLEFT,
            BidiClass::EN => C2_EUROPENUMBER,
            BidiClass::ES => C2_EUROPESEPARATOR,
            BidiClass::ET => C2_EUROPETERMINATOR,
            BidiClass::AN => C2_ARABICNUMBER,
            BidiClass::CS => C2_COMMONSEPARATOR,
            BidiClass::B => C2_BLOCKSEPARATOR,
            BidiClass::S => C2_SEGMENTSEPARATOR,
            BidiClass::WS => C2_WHITESPACE,
            BidiClass::BN
            | BidiClass::LRE
            | BidiClass::LRO
            | BidiClass::RLE
            | BidiClass::RLO
            | BidiClass::PDF
            | BidiClass::LRI
            | BidiClass::RLI
            | BidiClass::FSI
            | BidiClass::PDI => 0,
            _ => C2_OTHERNEUTRAL,
        },
        3 => {
            let mut flags = 0;
            let combining = unicode_normalization::char::canonical_combining_class(character);
            if category == GeneralCategory::NonspacingMark {
                flags |= C3_NONSPACING;
            }
            if combining != 0 {
                flags |= C3_DIACRITIC;
            }
            if is_dependent_vowel_mark(character) {
                flags |= C3_VOWELMARK;
            }
            if character.is_alphabetic() {
                flags |= C3_ALPHA;
            }
            match character.script() {
                Script::Hiragana => flags |= C3_HIRAGANA,
                Script::Katakana => flags |= C3_KATAKANA,
                Script::Han => flags |= C3_IDEOGRAPH,
                _ => {}
            }
            // Unicode width data covers East Asian W/F characters. The explicit
            // Halfwidth Forms interval preserves Windows' C3_HALFWIDTH signal.
            if is_assigned_halfwidth_form(code, category) {
                flags |= C3_HALFWIDTH;
            }
            if (0xff66..=0xff9f).contains(&code) {
                flags |= C3_KATAKANA;
            }
            if UnicodeWidthChar::width(character) == Some(2) {
                flags |= C3_FULLWIDTH;
            }
            if code == 0x0640 {
                flags |= C3_KASHIDA;
            }
            if is_windows_lexical_character(code, category) {
                flags |= C3_LEXICAL;
            }
            if is_symbol {
                flags |= C3_SYMBOL;
            }
            flags
        }
        _ => 0,
    }
}

fn is_assigned_halfwidth_form(
    code: u32,
    category: unicode_general_category::GeneralCategory,
) -> bool {
    use unicode_general_category::GeneralCategory;

    category != GeneralCategory::Unassigned
        && matches!(
            code,
            0xff61..=0xffbe
                | 0xffc2..=0xffc7
                | 0xffca..=0xffcf
                | 0xffd2..=0xffd7
                | 0xffda..=0xffdc
        )
}

fn is_windows_lexical_character(
    code: u32,
    category: unicode_general_category::GeneralCategory,
) -> bool {
    use unicode_general_category::GeneralCategory;

    // Windows' C3_LEXICAL is narrower than Unicode punctuation: it marks
    // word-forming/joining punctuation. Unicode dash punctuation supplies the
    // versioned dash set; WinNLS additionally treats '=', the feminine and
    // masculine ordinal indicators, and Arabic kashida as lexical. General
    // punctuation such as '!' deliberately remains unmarked.
    category == GeneralCategory::DashPunctuation
        || matches!(code, 0x003d | 0x00aa | 0x00ba | 0x0640)
}

fn is_dependent_vowel_mark(character: char) -> bool {
    use icu_properties::{CodePointMapData, props::IndicSyllabicCategory};

    CodePointMapData::<IndicSyllabicCategory>::new().get(character)
        == IndicSyllabicCategory::VowelDependent
}

pub(in crate::x64) fn encode_shift_jis_with_default(input: &str, default: u8) -> (Vec<u8>, bool) {
    let mut output = Vec::with_capacity(input.len());
    let mut used_default = false;
    for character in input.chars() {
        let mut utf8 = [0; 4];
        let source = character.encode_utf8(&mut utf8);
        let mut encoded = [0; 8];
        let (result, read, written) = encoding_rs::SHIFT_JIS
            .new_encoder()
            .encode_from_utf8_without_replacement(source, &mut encoded, true);
        if result == encoding_rs::EncoderResult::InputEmpty && read == source.len() {
            output.extend_from_slice(&encoded[..written]);
        } else {
            output.push(default);
            used_default = true;
        }
    }
    (output, used_default)
}

pub(in crate::x64) fn emulate_get_cp_info(unicorn: &mut Unicorn<'_, GuestState>) {
    const CP_ACP: u32 = 0;
    const CP_SHIFT_JIS: u32 = 932;
    const CP_INFO_SIZE: usize = 20;
    let result = (|| {
        let code_page = read_win64_import_argument(unicorn, 0)? as u32;
        let output = read_win64_import_argument(unicorn, 1)?;
        if code_page != CP_ACP && code_page != CP_SHIFT_JIS {
            unicorn.get_data_mut().windows_last_error = ERROR_INVALID_PARAMETER;
            unicorn
                .reg_write(RegisterX86::RAX, 0)
                .map_err(|error| format!("GetCPInfo could not write failure result: {error}"))?;
            return Ok(());
        }
        if output == 0 {
            return Err("GetCPInfo output pointer is null".to_string());
        }
        let output_end = output
            .checked_add(CP_INFO_SIZE as u64 - 1)
            .ok_or_else(|| "GetCPInfo output range overflows".to_string())?;
        let regions = unicorn
            .mem_regions()
            .map_err(|error| format!("GetCPInfo memory-map query failed: {error}"))?;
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
                    format!("GetCPInfo output {output:#x}..={output_end:#x} is not fully writable")
                })?;
            if region.end >= output_end {
                break;
            }
            cursor = region
                .end
                .checked_add(1)
                .ok_or_else(|| "GetCPInfo writable region overflows".to_string())?;
        }
        let mut info = [0u8; CP_INFO_SIZE];
        info[0..4].copy_from_slice(&2u32.to_le_bytes());
        info[4] = b'?';
        info[6..10].copy_from_slice(&[0x81, 0x9f, 0xe0, 0xfc]);
        unicorn
            .mem_write(output, &info)
            .map_err(|error| format!("GetCPInfo output {output:#x} is not writable: {error}"))?;
        unicorn
            .reg_write(RegisterX86::RAX, 1)
            .map_err(|error| format!("GetCPInfo could not write success result: {error}"))?;
        Ok(())
    })();
    if let Err(error) = result {
        if unicorn.get_data().callback_error.is_none() {
            unicorn.get_data_mut().callback_error = Some(error);
        }
        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
        let _ = unicorn.emu_stop();
    }
}

pub(super) fn emulate_strcat_s(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        let destination = read_win64_import_argument(unicorn, 0)?;
        let capacity = read_win64_import_argument(unicorn, 1)?;
        let source = read_win64_import_argument(unicorn, 2)?;
        if destination == 0 || capacity == 0 || capacity > (u64::MAX >> 1) {
            set_guest_crt_errno(unicorn, 22)?;
            return Ok(22);
        }
        if capacity > MAX_CRT_STRING_BYTES {
            return Err("strcat_s destination exceeds bounded string size".into());
        }
        if !guest_range_has_permission(unicorn, destination, capacity, Prot::WRITE)? {
            return Err("strcat_s destination is not fully writable".into());
        }
        let existing = read_strncpy_s_source(unicorn, destination, capacity)?;
        let prefix = existing.iter().position(|byte| *byte == 0);
        let error = if source == 0 || prefix.is_none() {
            22
        } else {
            let prefix = prefix.unwrap();
            let remaining = capacity - prefix as u64;
            let bytes = read_strncpy_s_source(unicorn, source, remaining)?;
            let end = bytes.iter().position(|byte| *byte == 0);
            let source_span = end.map_or(remaining, |n| n as u64 + 1);
            let source_end = source
                .checked_add(source_span)
                .ok_or_else(|| "strcat_s source overflow".to_string())?;
            let destination_end = destination
                .checked_add(capacity)
                .ok_or_else(|| "strcat_s destination overflow".to_string())?;
            if destination < source_end && source < destination_end {
                22
            } else if let Some(end) = end {
                unicorn
                    .mem_write(destination + prefix as u64, &bytes[..=end])
                    .map_err(|e| format!("strcat_s write: {e}"))?;
                return Ok(0);
            } else {
                34
            }
        };
        unicorn
            .mem_write(destination, &[0])
            .map_err(|e| e.to_string())?;
        set_guest_crt_errno(unicorn, error)?;
        Ok(error as u64)
    })();
    finish_guest_stdio(unicorn, result);
}

pub(super) fn emulate_strncpy_s(unicorn: &mut Unicorn<'_, GuestState>) {
    emulate_secure_string_copy(unicorn, true);
}

pub(super) fn emulate_secure_string_copy(unicorn: &mut Unicorn<'_, GuestState>, counted: bool) {
    const EINVAL: u32 = 22;
    const ERANGE: u32 = 34;
    const STRUNCATE: u32 = 80;
    const TRUNCATE: u64 = u64::MAX;
    const RSIZE_MAX: u64 = u64::MAX >> 1;

    let result = (|| -> Result<(u32, bool), String> {
        let destination = read_win64_import_argument(unicorn, 0)?;
        let destination_size = read_win64_import_argument(unicorn, 1)?;
        let source = read_win64_import_argument(unicorn, 2)?;
        // strcpy_s must find a terminator within the destination capacity;
        // it has no fourth argument and never permits truncation.
        let count = if counted {
            read_win64_import_argument(unicorn, 3)?
        } else {
            destination_size
        };

        if destination == 0 || destination_size == 0 {
            return Ok((EINVAL, true));
        }
        if destination_size > RSIZE_MAX {
            return Ok((EINVAL, true));
        }
        if destination_size > MAX_CRT_STRING_BYTES {
            return Err(format!(
                "strncpy_s destination size {destination_size} exceeds bounded {MAX_CRT_STRING_BYTES} bytes"
            ));
        }
        if !guest_range_has_permission(unicorn, destination, destination_size, Prot::WRITE)? {
            return Err(format!(
                "strncpy_s destination range {destination:#x}+{destination_size} is not fully writable"
            ));
        }
        if count != TRUNCATE && count > RSIZE_MAX {
            unicorn
                .mem_write(destination, &[0])
                .map_err(|error| format!("strncpy_s destination reset failed: {error}"))?;
            return Ok((EINVAL, true));
        }
        if source == 0 {
            unicorn
                .mem_write(destination, &[0])
                .map_err(|error| format!("strncpy_s destination reset failed: {error}"))?;
            return Ok((EINVAL, true));
        }

        let read_limit = if count == TRUNCATE {
            destination_size
        } else {
            count.min(destination_size)
        };
        let source_bytes = read_strncpy_s_source(unicorn, source, read_limit)?;
        let terminator = source_bytes.iter().position(|byte| *byte == 0);
        let source_span = terminator.map_or(read_limit, |index| index as u64 + 1);
        if source_span != 0 {
            let destination_end = destination
                .checked_add(destination_size)
                .ok_or_else(|| "strncpy_s destination range overflow".to_string())?;
            let source_end = source
                .checked_add(source_span)
                .ok_or_else(|| "strncpy_s source range overflow".to_string())?;
            if destination < source_end && source < destination_end {
                unicorn
                    .mem_write(destination, &[0])
                    .map_err(|error| format!("strncpy_s destination reset failed: {error}"))?;
                return Ok((EINVAL, true));
            }
        }

        let (mut output, errno, set_errno) = if let Some(terminator) = terminator {
            (source_bytes[..terminator].to_vec(), 0, false)
        } else if count == TRUNCATE {
            let copied = destination_size.saturating_sub(1) as usize;
            (source_bytes[..copied].to_vec(), STRUNCATE, false)
        } else if count < destination_size {
            (source_bytes, 0, false)
        } else {
            unicorn
                .mem_write(destination, &[0])
                .map_err(|error| format!("strncpy_s destination reset failed: {error}"))?;
            return Ok((ERANGE, true));
        };
        output.push(0);
        unicorn
            .mem_write(destination, &output)
            .map_err(|error| format!("strncpy_s destination write failed: {error}"))?;
        Ok((errno, set_errno))
    })();

    match result {
        Ok((errno, set_errno)) => {
            if set_errno {
                if let Err(error) = set_guest_crt_errno(unicorn, errno) {
                    finish_guest_stdio(unicorn, Err(error));
                    return;
                }
            }
            let _ = unicorn.reg_write(RegisterX86::RAX, u64::from(errno));
        }
        Err(error) => {
            if unicorn.get_data().callback_error.is_none() {
                unicorn.get_data_mut().callback_error = Some(error);
            }
            let _ = unicorn.emu_stop();
        }
    }
}

pub(super) fn read_strncpy_s_source(
    unicorn: &Unicorn<'_, GuestState>,
    source: u64,
    limit: u64,
) -> Result<Vec<u8>, String> {
    let regions = unicorn
        .mem_regions()
        .map_err(|error| format!("strncpy_s memory-map query failed: {error}"))?;
    let mut bytes = Vec::new();
    let mut cursor = source;
    let mut remaining = limit;
    while remaining != 0 {
        let region = regions
            .iter()
            .find(|region| {
                region.begin <= cursor
                    && cursor <= region.end
                    && region.perms & Prot::READ.0 as u32 == Prot::READ.0 as u32
            })
            .ok_or_else(|| format!("strncpy_s source at {cursor:#x} is not readable"))?;
        let available = region
            .end
            .checked_sub(cursor)
            .and_then(|length| length.checked_add(1))
            .ok_or_else(|| "strncpy_s source range overflow".to_string())?;
        let chunk_length = available.min(remaining);
        let chunk = unicorn
            .mem_read_as_vec(
                cursor,
                usize::try_from(chunk_length)
                    .map_err(|_| "strncpy_s source length does not fit usize".to_string())?,
            )
            .map_err(|error| format!("strncpy_s source read failed: {error}"))?;
        if let Some(terminator) = chunk.iter().position(|byte| *byte == 0) {
            bytes.extend_from_slice(&chunk[..=terminator]);
            break;
        }
        bytes.extend_from_slice(&chunk);
        remaining -= chunk_length;
        cursor = cursor
            .checked_add(chunk_length)
            .ok_or_else(|| "strncpy_s source range overflow".to_string())?;
    }
    Ok(bytes)
}

pub(super) fn emulate_mbsupr_s(unicorn: &mut Unicorn<'_, GuestState>) {
    let result = (|| -> Result<u64, String> {
        let pointer = read_win64_import_argument(unicorn, 0)?;
        let capacity = read_win64_import_argument(unicorn, 1)?;
        if pointer == 0 || capacity == 0 {
            set_guest_crt_errno(unicorn, 22)?;
            return Ok(22);
        }
        if capacity > MAX_CRT_STRING_BYTES {
            return Err("_mbsupr_s buffer exceeds bound".into());
        }
        if !guest_range_has_permission(unicorn, pointer, capacity, Prot::READ | Prot::WRITE)? {
            return Err("_mbsupr_s buffer is not readable and writable".into());
        }
        let bytes = read_strncpy_s_source(unicorn, pointer, capacity)?;
        let Some(end) = bytes.iter().position(|b| *b == 0) else {
            unicorn
                .mem_write(pointer, &[0])
                .map_err(|e| e.to_string())?;
            set_guest_crt_errno(unicorn, 34)?;
            return Ok(34);
        };
        let mut output = Vec::with_capacity(end + 1);
        let mut i = 0;
        while i < end {
            let lead = bytes[i];
            if matches!(lead, 0x81..=0x9f | 0xe0..=0xfc) {
                if i + 1 >= end || !matches!(bytes[i + 1], 0x40..=0x7e | 0x80..=0xfc) {
                    unicorn
                        .mem_write(pointer, &[0])
                        .map_err(|e| e.to_string())?;
                    set_guest_crt_errno(unicorn, 42)?;
                    return Ok(42);
                }
                let pair = &bytes[i..i + 2];
                let (decoded, malformed) = encoding_rs::SHIFT_JIS.decode_without_bom_handling(pair);
                if malformed {
                    return Err("_mbsupr_s unmapped Shift-JIS character".into());
                }
                let upper = decoded.to_uppercase();
                if upper == decoded {
                    output.extend_from_slice(pair);
                } else {
                    let (encoded, substituted) = encode_shift_jis_with_default(&upper, b'?');
                    if substituted || encoded.len() != 2 {
                        return Err("_mbsupr_s unsupported case mapping".into());
                    }
                    output.extend_from_slice(&encoded);
                }
                i += 2;
            } else {
                output.push(lead.to_ascii_uppercase());
                i += 1;
            }
        }
        output.push(0);
        unicorn
            .mem_write(pointer, &output)
            .map_err(|e| e.to_string())?;
        Ok(0)
    })();
    finish_guest_stdio(unicorn, result);
}
