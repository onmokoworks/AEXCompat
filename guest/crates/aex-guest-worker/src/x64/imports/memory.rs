//! Process and private heaps, allocation ownership, and pointer encoding.

use super::dispatch::LegacyWin64Import;
use super::helpers::read_win64_import_argument;
use crate::x64::callbacks::ensure_crt_heap_mapping;
use crate::x64::files::finish_guest_stdio;
use crate::x64::types::GuestState;
use crate::x64::{
    AtomicOrdering, BTreeSet, CRT_HEAP_BASE, CRT_HEAP_END, CrtHeapError, HEAP_ALLOC_ALLOWED_FLAGS,
    HEAP_GENERATE_EXCEPTIONS, HEAP_NO_SERIALIZE, HEAP_REALLOC_ALLOWED_FLAGS,
    HEAP_REALLOC_IN_PLACE_ONLY, HEAP_ZERO_MEMORY, NEXT_PRIVATE_HEAP_TOKEN, PRIVATE_HEAP_TOKEN_BASE,
    PROCESS_HEAP_HANDLE, RegisterX86, Unicorn,
};

fn fail_process_heap(unicorn: &mut Unicorn<'_, GuestState>, error: String) {
    if unicorn.get_data().callback_error.is_none() {
        unicorn.get_data_mut().callback_error = Some(error);
    }
    let _ = unicorn.reg_write(RegisterX86::RAX, 0);
    let _ = unicorn.emu_stop();
}

fn require_process_heap_handle(
    unicorn: &mut Unicorn<'_, GuestState>,
    operation: &str,
) -> Result<u64, String> {
    let handle = read_win64_import_argument(unicorn, 0)?;
    if handle != PROCESS_HEAP_HANDLE
        && !unicorn
            .get_data()
            .windows_private_heaps
            .contains_key(&handle)
    {
        return Err(format!(
            "{operation} rejected unknown heap handle {handle:#x}"
        ));
    }
    Ok(handle)
}

fn require_heap_allocation_owner(
    unicorn: &Unicorn<'_, GuestState>,
    operation: &str,
    handle: u64,
    pointer: u64,
) -> Result<(), String> {
    if handle == PROCESS_HEAP_HANDLE {
        if unicorn
            .get_data()
            .windows_private_heaps
            .values()
            .any(|allocations| allocations.contains(&pointer))
        {
            return Err(format!(
                "{operation} rejected private allocation {pointer:#x} on the process heap"
            ));
        }
    } else if !unicorn
        .get_data()
        .windows_private_heaps
        .get(&handle)
        .is_some_and(|allocations| allocations.contains(&pointer))
    {
        return Err(format!(
            "{operation} rejected allocation {pointer:#x} not owned by heap {handle:#x}"
        ));
    }
    Ok(())
}

pub(super) fn emulate_private_heap_lifecycle(
    unicorn: &mut Unicorn<'_, GuestState>,
    operation: LegacyWin64Import,
) {
    match operation {
        LegacyWin64Import::HeapCreate => {
            let flags = read_win64_import_argument(unicorn, 0).unwrap_or(u64::MAX);
            let initial_size = read_win64_import_argument(unicorn, 1).unwrap_or(u64::MAX);
            let maximum_size = read_win64_import_argument(unicorn, 2).unwrap_or(u64::MAX);
            if flags & !u64::from(HEAP_NO_SERIALIZE) != 0
                || initial_size != 0
                || maximum_size != 0
                || unicorn.get_data().windows_private_heaps.len() >= 64
            {
                let _ = unicorn.reg_write(RegisterX86::RAX, 0);
                return;
            }
            let generation = NEXT_PRIVATE_HEAP_TOKEN.fetch_add(1, AtomicOrdering::Relaxed);
            let Some(handle) = PRIVATE_HEAP_TOKEN_BASE.checked_add(generation) else {
                let _ = unicorn.reg_write(RegisterX86::RAX, 0);
                return;
            };
            unicorn
                .get_data_mut()
                .windows_private_heaps
                .insert(handle, BTreeSet::new());
            let _ = unicorn.reg_write(RegisterX86::RAX, handle);
        }
        LegacyWin64Import::HeapDestroy => {
            let handle = read_win64_import_argument(unicorn, 0).unwrap_or_default();
            if handle == PROCESS_HEAP_HANDLE {
                return fail_process_heap(unicorn, "HeapDestroy rejected the process heap".into());
            }
            let Some(allocations) = unicorn.get_data_mut().windows_private_heaps.remove(&handle)
            else {
                return fail_process_heap(
                    unicorn,
                    format!("HeapDestroy rejected unknown heap handle {handle:#x}"),
                );
            };
            for pointer in allocations {
                match unicorn.get_data_mut().crt_heap.remove_process_heap(pointer) {
                    Ok(_) => {}
                    Err(error) => {
                        return fail_process_heap(
                            unicorn,
                            format!("HeapDestroy allocation {pointer:#x} removal failed: {error}"),
                        );
                    }
                }
            }
            let _ = unicorn.reg_write(RegisterX86::RAX, 1);
        }
        _ => fail_process_heap(unicorn, "invalid private heap lifecycle operation".into()),
    }
}

fn read_process_heap_flags(
    unicorn: &mut Unicorn<'_, GuestState>,
    operation: &str,
    allowed: u32,
) -> Result<u32, String> {
    let flags = u32::try_from(read_win64_import_argument(unicorn, 1)?)
        .map_err(|_| format!("{operation} flags exceed DWORD"))?;
    let unsupported = flags & !allowed;
    if unsupported != 0 {
        let generate = flags & HEAP_GENERATE_EXCEPTIONS != 0;
        return Err(format!(
            "{operation} flags {flags:#x} include unsupported bits {unsupported:#x}{}",
            if generate {
                " (HEAP_GENERATE_EXCEPTIONS is not modeled)"
            } else {
                ""
            }
        ));
    }
    Ok(flags)
}

pub(super) fn emulate_process_heap(
    unicorn: &mut Unicorn<'_, GuestState>,
    operation: LegacyWin64Import,
) {
    match operation {
        LegacyWin64Import::HeapAlloc => emulate_heap_alloc(unicorn),
        LegacyWin64Import::HeapFree => emulate_heap_free(unicorn),
        LegacyWin64Import::HeapReAlloc => emulate_heap_realloc(unicorn),
        _ => fail_process_heap(unicorn, "invalid process heap operation".into()),
    }
}

pub(in crate::x64) fn allocate_process_heap_region(
    unicorn: &mut Unicorn<'_, GuestState>,
    handle: u64,
    size: u64,
) -> Result<u64, CrtHeapError> {
    ensure_crt_heap_mapping(unicorn)?;
    let allocation = unicorn
        .get_data()
        .crt_heap
        .prepare_process_heap_allocation(size)?;
    let pointer = unicorn
        .get_data()
        .crt_heap
        .first_fit(CRT_HEAP_BASE, CRT_HEAP_END, allocation)?;
    unicorn
        .get_data_mut()
        .crt_heap
        .insert(pointer, allocation)?;
    if handle != PROCESS_HEAP_HANDLE {
        let Some(allocations) = unicorn
            .get_data_mut()
            .windows_private_heaps
            .get_mut(&handle)
        else {
            let _ = unicorn.get_data_mut().crt_heap.remove_process_heap(pointer);
            return Err(CrtHeapError::AllocatorMismatch);
        };
        allocations.insert(pointer);
    }
    Ok(pointer)
}

pub(in crate::x64) fn free_process_heap_region(
    unicorn: &mut Unicorn<'_, GuestState>,
    handle: u64,
    pointer: u64,
) -> Result<(), String> {
    unicorn
        .get_data_mut()
        .crt_heap
        .remove_process_heap(pointer)
        .map_err(|error| error.to_string())?;
    if handle != PROCESS_HEAP_HANDLE {
        if let Some(allocations) = unicorn
            .get_data_mut()
            .windows_private_heaps
            .get_mut(&handle)
        {
            allocations.remove(&pointer);
        }
    }
    Ok(())
}

fn emulate_heap_alloc(unicorn: &mut Unicorn<'_, GuestState>) {
    let arguments = (|| -> Result<(u64, u32, u64), String> {
        let handle = require_process_heap_handle(unicorn, "HeapAlloc")?;
        let flags = read_process_heap_flags(unicorn, "HeapAlloc", HEAP_ALLOC_ALLOWED_FLAGS)?;
        let size = read_win64_import_argument(unicorn, 2)?;
        Ok((handle, flags, size))
    })();
    let (handle, flags, size) = match arguments {
        Ok(arguments) => arguments,
        Err(error) => return fail_process_heap(unicorn, error),
    };

    let pointer = match allocate_process_heap_region(unicorn, handle, size) {
        Ok(pointer) => pointer,
        Err(_) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, 0);
            return;
        }
    };
    if flags & HEAP_ZERO_MEMORY != 0 {
        let length = size.max(1) as usize;
        if let Err(error) = unicorn.mem_write(pointer, &vec![0; length]) {
            let _ = free_process_heap_region(unicorn, handle, pointer);
            return fail_process_heap(unicorn, format!("HeapAlloc zero-fill failed: {error}"));
        }
    }
    let _ = unicorn.reg_write(RegisterX86::RAX, pointer);
}

fn emulate_heap_free(unicorn: &mut Unicorn<'_, GuestState>) {
    let (handle, pointer) = match (|| -> Result<(u64, u64), String> {
        let handle = require_process_heap_handle(unicorn, "HeapFree")?;
        let _ = read_process_heap_flags(unicorn, "HeapFree", HEAP_NO_SERIALIZE)?;
        let pointer = read_win64_import_argument(unicorn, 2)?;
        if pointer != 0 {
            require_heap_allocation_owner(unicorn, "HeapFree", handle, pointer)?;
        }
        Ok((handle, pointer))
    })() {
        Ok(pointer) => pointer,
        Err(error) => return fail_process_heap(unicorn, error),
    };
    if pointer == 0 {
        let _ = unicorn.reg_write(RegisterX86::RAX, 1);
        return;
    }
    match free_process_heap_region(unicorn, handle, pointer) {
        Ok(()) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, 1);
        }
        Err(error) => fail_process_heap(unicorn, format!("HeapFree failed: {error}")),
    }
}

fn emulate_heap_realloc(unicorn: &mut Unicorn<'_, GuestState>) {
    let arguments = (|| -> Result<(u64, u32, u64, u64), String> {
        let handle = require_process_heap_handle(unicorn, "HeapReAlloc")?;
        let flags = read_process_heap_flags(unicorn, "HeapReAlloc", HEAP_REALLOC_ALLOWED_FLAGS)?;
        let pointer = read_win64_import_argument(unicorn, 2)?;
        let size = read_win64_import_argument(unicorn, 3)?;
        if pointer == 0 {
            return Err("HeapReAlloc pointer is null".into());
        }
        require_heap_allocation_owner(unicorn, "HeapReAlloc", handle, pointer)?;
        Ok((handle, flags, pointer, size))
    })();
    let (handle, flags, pointer, size) = match arguments {
        Ok(arguments) => arguments,
        Err(error) => return fail_process_heap(unicorn, error),
    };

    let old = match unicorn.get_data().crt_heap.process_heap_allocation(pointer) {
        Ok(allocation) => allocation,
        Err(error) => return fail_process_heap(unicorn, format!("HeapReAlloc failed: {error}")),
    };
    let in_place = match unicorn
        .get_data()
        .crt_heap
        .prepare_process_heap_in_place_reallocation(pointer, size)
    {
        Ok(replacement) => replacement,
        Err(CrtHeapError::ForeignOrFreedPointer | CrtHeapError::AllocatorMismatch) => {
            return fail_process_heap(unicorn, "HeapReAlloc rejected foreign allocation".into());
        }
        Err(_) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, 0);
            return;
        }
    };
    if let Some(replacement) = in_place {
        if flags & HEAP_ZERO_MEMORY != 0 && replacement.requested_size > old.requested_size {
            let extra = (replacement.requested_size - old.requested_size) as usize;
            if let Err(error) = unicorn.mem_write(pointer + old.requested_size, &vec![0; extra]) {
                return fail_process_heap(
                    unicorn,
                    format!("HeapReAlloc zero-extend failed: {error}"),
                );
            }
        }
        if let Err(error) = unicorn
            .get_data_mut()
            .crt_heap
            .commit_process_heap_reallocation(pointer, pointer, replacement)
        {
            return fail_process_heap(unicorn, format!("HeapReAlloc commit failed: {error}"));
        }
        let _ = unicorn.reg_write(RegisterX86::RAX, pointer);
        return;
    }
    if flags & HEAP_REALLOC_IN_PLACE_ONLY != 0 {
        let _ = unicorn.reg_write(RegisterX86::RAX, 0);
        return;
    }

    let replacement = match unicorn
        .get_data()
        .crt_heap
        .prepare_process_heap_reallocation(pointer, size)
    {
        Ok(allocation) => allocation,
        Err(_) => {
            let _ = unicorn.reg_write(RegisterX86::RAX, 0);
            return;
        }
    };
    let new_pointer =
        match unicorn
            .get_data()
            .crt_heap
            .first_fit(CRT_HEAP_BASE, CRT_HEAP_END, replacement)
        {
            Ok(pointer) => pointer,
            Err(_) => {
                let _ = unicorn.reg_write(RegisterX86::RAX, 0);
                return;
            }
        };
    let copy_length = old.requested_size.min(replacement.requested_size) as usize;
    let move_result = (|| -> Result<(), String> {
        if copy_length > 0 {
            let bytes = unicorn
                .mem_read_as_vec(pointer, copy_length)
                .map_err(|error| format!("HeapReAlloc read old block failed: {error}"))?;
            unicorn
                .mem_write(new_pointer, &bytes)
                .map_err(|error| format!("HeapReAlloc write new block failed: {error}"))?;
        }
        if flags & HEAP_ZERO_MEMORY != 0 && replacement.requested_size > old.requested_size {
            let extra = (replacement.requested_size - old.requested_size) as usize;
            unicorn
                .mem_write(new_pointer + old.requested_size, &vec![0; extra])
                .map_err(|error| format!("HeapReAlloc zero-extend failed: {error}"))?;
        }
        Ok(())
    })();
    if let Err(error) = move_result {
        return fail_process_heap(unicorn, error);
    }
    match unicorn
        .get_data_mut()
        .crt_heap
        .commit_process_heap_reallocation(pointer, new_pointer, replacement)
    {
        Ok(_) => {}
        Err(error) => {
            return fail_process_heap(unicorn, format!("HeapReAlloc commit failed: {error}"));
        }
    }
    if handle != PROCESS_HEAP_HANDLE {
        let Some(allocations) = unicorn
            .get_data_mut()
            .windows_private_heaps
            .get_mut(&handle)
        else {
            return fail_process_heap(unicorn, "HeapReAlloc lost private heap ownership".into());
        };
        allocations.remove(&pointer);
        allocations.insert(new_pointer);
    }
    let _ = unicorn.reg_write(RegisterX86::RAX, new_pointer);
}

// Windows exposes only an opaque reversible representation, scoped to a process.
// Keep the guest process key in host state; never dereference either value.
pub(super) fn emulate_windows_pointer_encoding(
    unicorn: &mut Unicorn<'_, GuestState>,
    decode: bool,
) {
    use std::hash::BuildHasher;
    let result = (|| -> Result<u64, String> {
        let pointer = read_win64_import_argument(unicorn, 0)?;
        let key = *unicorn
            .get_data_mut()
            .pointer_encoding_key
            .get_or_insert_with(|| {
                // RandomState obtains a fresh keyed hasher from the host's random
                // seed machinery. The odd key cannot be zero, including for NULL.
                std::collections::hash_map::RandomState::new()
                    .hash_one("AEXCompat guest pointer encoding")
                    | 1
            });
        let rotation = (key & 63) as u32;
        Ok(if decode {
            pointer.rotate_left(rotation) ^ key
        } else {
            (pointer ^ key).rotate_right(rotation)
        })
    })();
    finish_guest_stdio(unicorn, result);
}
