//! AEXS shared-section layout, mapped slot I/O, and in-session growth.

use super::session::{POST_TERMINATION_COLLECT_TIMEOUT, RenderSession};
use super::transport::OwnedHandle;
use crate::image_render::RenderPixelFormat;
use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    PAGE_READWRITE, UnmapViewOfFile,
};

// Protocol constants mirroring the worker (`worker_render_session.hpp`).
pub(super) const HEADER_BYTES: usize = 4096;
pub(super) const SLOT_ALIGNMENT: usize = 4096;
pub(super) const HEADER_MAGIC: u32 = 0x5358_4541; // "AEXS" little-endian
/// Version stamped in the shared-section header (`VERSION_OFFSET`) and validated
/// by both broker and worker. Distinct from the message version so it can track
/// the shared-memory LAYOUT: bumped to 2 when layer slots became per-layer sized
/// (#264), then to 3 when layer pixels left the section entirely and now travel
/// as inherited per-layer file HANDLEs (#268), so the section is header + input +
/// output only. A stale broker/worker pair whose layouts disagree fails closed on
/// the header check (in both directions) instead of reading the wrong bytes.
const SESSION_HEADER_VERSION: u32 = 3;
const NATIVE_INPUT_HEADER_VERSION: u32 = 4;
/// Fail-closed cap on the whole section for pathological configurations
/// (protocol §6); ordinary full-HD sessions stay far below it.
pub(super) const SECTION_HARD_CAP_BYTES: u64 = 1 << 30;
pub(super) const MAGIC_OFFSET: usize = 0;
pub(super) const VERSION_OFFSET: usize = 4;
pub(super) const DEPTH_CODE_OFFSET: usize = 8;
pub(super) const MAX_WIDTH_OFFSET: usize = 12;
pub(super) const MAX_HEIGHT_OFFSET: usize = 16;
pub(super) const LAYER_SLOT_COUNT_OFFSET: usize = 20;
pub(super) const INPUT_GENERATION_OFFSET: usize = 24;
pub(super) const OUTPUT_GENERATION_OFFSET: usize = 28;
pub(super) const FRAME_WIDTH_OFFSET: usize = 32;
pub(super) const FRAME_HEIGHT_OFFSET: usize = 36;

pub(super) fn align_slot(bytes: usize) -> usize {
    bytes.div_ceil(SLOT_ALIGNMENT) * SLOT_ALIGNMENT
}

pub(super) fn depth_code(pixel_format: RenderPixelFormat) -> u32 {
    match pixel_format {
        RenderPixelFormat::Argb8 => 8,
        RenderPixelFormat::Argb16 => 16,
        RenderPixelFormat::Argb32f => 32,
    }
}
/// Broker-side transport: the mapped section view plus the request pipe write
/// end. The response pipe read end is owned by the reader thread.
pub(super) struct SessionTransport {
    pub(super) request_write: Option<OwnedHandle>,
    pub(super) section: OwnedHandle,
    pub(super) view: *mut u8,
    pub(super) section_bytes: usize,
}

impl SessionTransport {
    pub(super) fn read_header_u32(&self, offset: usize) -> u32 {
        debug_assert!(offset + 4 <= HEADER_BYTES);
        let mut bytes = [0u8; 4];
        unsafe {
            std::ptr::copy_nonoverlapping(self.view.add(offset), bytes.as_mut_ptr(), 4);
        }
        u32::from_le_bytes(bytes)
    }

    pub(super) fn write_header_u32(&mut self, offset: usize, value: u32) {
        debug_assert!(offset + 4 <= HEADER_BYTES);
        unsafe {
            std::ptr::copy_nonoverlapping(value.to_le_bytes().as_ptr(), self.view.add(offset), 4);
        }
    }

    pub(super) fn write_input_slot(&mut self, rgba: &[u8]) {
        debug_assert!(HEADER_BYTES + rgba.len() <= self.section_bytes);
        unsafe {
            std::ptr::copy_nonoverlapping(rgba.as_ptr(), self.view.add(HEADER_BYTES), rgba.len());
        }
    }

    pub(super) fn read_output_slot(&self, offset: usize, bytes: usize) -> Vec<u8> {
        debug_assert!(offset + bytes <= self.section_bytes);
        let mut output = vec![0u8; bytes];
        unsafe {
            std::ptr::copy_nonoverlapping(self.view.add(offset), output.as_mut_ptr(), bytes);
        }
        output
    }

    /// Replaces the mapped section with a larger one (in-session grow, protocol
    /// §3), keeping the request pipe. Unmaps the current view and drops the
    /// current section handle (CloseHandle), then adopts the grown section.
    pub(super) fn adopt_section(
        &mut self,
        section: OwnedHandle,
        view: *mut u8,
        section_bytes: usize,
    ) {
        if !self.view.is_null() {
            let address = MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.view as *mut _,
            };
            unsafe {
                UnmapViewOfFile(address);
            }
        }
        // Assigning drops the previous OwnedHandle, closing the old section.
        self.section = section;
        self.view = view;
        self.section_bytes = section_bytes;
    }
}

/// Writes a header u32 into a raw mapped view (used to initialise a grown
/// section before it is adopted, when no `SessionTransport` owns it yet).
fn write_header_u32_raw(view: *mut u8, offset: usize, value: u32) {
    debug_assert!(offset + 4 <= HEADER_BYTES);
    unsafe {
        std::ptr::copy_nonoverlapping(value.to_le_bytes().as_ptr(), view.add(offset), 4);
    }
}

/// Initialises the broker-owned static header (and generation/frame fields) of a
/// freshly mapped section, exactly as `open` does, so the worker's
/// `static_header_matches` passes after it adopts the grown section. The worker
/// overwrites the output generation and frame dimensions when it transfers the
/// pending frame; `generation` seeds them consistently in the meantime.
fn init_section_header(view: *mut u8, geometry: &SessionGeometry, generation: u32) {
    write_header_u32_raw(view, MAGIC_OFFSET, HEADER_MAGIC);
    write_header_u32_raw(view, VERSION_OFFSET, geometry.header_version());
    write_header_u32_raw(view, DEPTH_CODE_OFFSET, depth_code(geometry.pixel_format));
    write_header_u32_raw(view, MAX_WIDTH_OFFSET, geometry.width);
    write_header_u32_raw(view, MAX_HEIGHT_OFFSET, geometry.height);
    write_header_u32_raw(view, LAYER_SLOT_COUNT_OFFSET, geometry.layer_slot_count);
    write_header_u32_raw(view, INPUT_GENERATION_OFFSET, generation);
    write_header_u32_raw(view, OUTPUT_GENERATION_OFFSET, generation);
    write_header_u32_raw(view, FRAME_WIDTH_OFFSET, geometry.width);
    write_header_u32_raw(view, FRAME_HEIGHT_OFFSET, geometry.height);
}

impl Drop for SessionTransport {
    fn drop(&mut self) {
        if !self.view.is_null() {
            let address = MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.view as *mut _,
            };
            unsafe {
                UnmapViewOfFile(address);
            }
        }
    }
}

/// One frame's worth of session geometry, computed identically on both sides
/// (protocol §6); the worker refuses to start when its own computation of the
/// expected section size is not covered by the mapped view.
#[derive(Clone, Copy)]
pub(super) struct SessionGeometry {
    pub(super) width: u32,
    pub(super) height: u32,
    /// Output slot capacity, decoupled from the render dimensions (#261): the
    /// output slot holds up to `output_capacity_width * output_capacity_height`
    /// pixels so an expand-output effect can render larger than the input
    /// without changing the render geometry (in_data extent / full resolution,
    /// which stay `width`/`height`). Starts equal to `width`/`height` and is
    /// raised in place by an in-session grow (#262) when an expand overruns the
    /// launch slot.
    pub(super) output_capacity_width: u32,
    pub(super) output_capacity_height: u32,
    pub(super) pixel_format: RenderPixelFormat,
    pub(super) native_input: bool,
    /// Number of layers, retained only for the header `LAYER_SLOT_COUNT_OFFSET`
    /// field so the worker can cross-check it against the `session-layers`
    /// trailer count. Layer PIXELS no longer occupy the section (#268): they
    /// travel as inherited per-layer file HANDLEs, so this count does not size
    /// the section. Zero when there are no layers.
    pub(super) layer_slot_count: u32,
}

impl SessionGeometry {
    pub(super) fn header_version(&self) -> u32 {
        if self.native_input {
            NATIVE_INPUT_HEADER_VERSION
        } else {
            SESSION_HEADER_VERSION
        }
    }
    pub(super) fn input_pixel_bytes(&self) -> usize {
        if self.native_input {
            self.pixel_format.bytes_per_pixel() as usize
        } else {
            4
        }
    }
    pub(super) fn input_slot_bytes(&self) -> usize {
        self.width as usize * self.height as usize * self.input_pixel_bytes()
    }
    pub(super) fn output_slot_bytes(&self) -> usize {
        self.output_capacity_width as usize
            * self.output_capacity_height as usize
            * self.pixel_format.bytes_per_pixel() as usize
    }
    pub(super) fn output_slot_offset(&self) -> usize {
        HEADER_BYTES + align_slot(self.input_slot_bytes())
    }
    /// The section holds only header + input + output (#268); layer pixels
    /// travel as inherited file HANDLEs, not section slots.
    pub(super) fn section_bytes(&self) -> usize {
        self.output_slot_offset() + align_slot(self.output_slot_bytes())
    }
}

/// The section holds only header + input + a worst-case-expanded output slot
/// (#268): layer pixels left the section and travel as inherited per-layer file
/// HANDLEs, so the aggregate section cap is no longer a function of layer count
/// or size. For any render whose primary dimensions pass the shared image-buffer
/// bounds (`MAX_DIMENSION`/`MAX_PIXELS`), input (<= 64 MiB) plus a
/// `MAX_RESIZE_DIMENSION`-per-axis 32-bit-float output (<= 256 MiB) is far under
/// `SECTION_HARD_CAP_BYTES`, so the resident classic session can structurally
/// represent every layered config the one-shot path can (#98 W4, #264). `open`
/// still fail-closes on `section_bytes() > SECTION_HARD_CAP_BYTES` as pure
/// defense in depth; there is no longer a section-fit eligibility carve-out that
/// keeps a large-layer render on the one-shot path.

impl RenderSession {
    /// In-session output-slot grow (protocol §3, issue #262). The worker
    /// reported an expand that overran the launch slot; rather than tearing the
    /// session down and re-opening (which replays SEQUENCE/FRAME setup and
    /// setdown in a fresh worker), create a larger section, duplicate it into the
    /// same worker, and let it transfer the already-rendered frame. The render
    /// lifecycle ran exactly once, matching the one-shot path. The caller already
    /// bounded `(width, height)` and confirmed it exceeds the current capacity.
    pub(super) fn grow_output_capacity(
        &mut self,
        frame_index: u32,
        width: u32,
        height: u32,
    ) -> io::Result<()> {
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        // The grown geometry keeps the render dimensions and layout, raising only
        // the output-slot capacity to the effect's requested output size.
        let mut grown = self.geometry;
        grown.output_capacity_width = width;
        grown.output_capacity_height = height;
        let section_bytes = grown.section_bytes();
        if section_bytes as u64 > SECTION_HARD_CAP_BYTES {
            return Err(self.invalidate(
                "resize_out_of_range",
                format!("frame {frame_index} grow to {width}x{height} exceeds the section cap"),
                true,
                POST_TERMINATION_COLLECT_TIMEOUT,
            ));
        }
        // The grown section is handed to the worker by DuplicateHandle, not by
        // inheritance, so it is created non-inheritable (null security): no other
        // spawned process should ever inherit this section carrying rendered
        // image bytes. On any failure below the current section stays live and
        // the session is invalidated.
        let section = match OwnedHandle::new(unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                null(),
                PAGE_READWRITE,
                ((section_bytes as u64) >> 32) as u32,
                section_bytes as u32,
                null(),
            )
        }) {
            Ok(section) => section,
            Err(error) => {
                return Err(self.invalidate(
                    "grow_section_failed",
                    format!("frame {frame_index} grow could not create the section: {error}"),
                    true,
                    POST_TERMINATION_COLLECT_TIMEOUT,
                ));
            }
        };
        let view_address = unsafe { MapViewOfFile(section.raw(), FILE_MAP_ALL_ACCESS, 0, 0, 0) };
        if view_address.Value.is_null() {
            return Err(self.invalidate(
                "grow_section_failed",
                format!("frame {frame_index} grow could not map the section"),
                true,
                POST_TERMINATION_COLLECT_TIMEOUT,
            ));
        }
        let view = view_address.Value as *mut u8;
        // Establish the static header the worker re-validates after adopting; the
        // layer slots stay uninitialised because the worker cached the layers
        // privately at open and never re-reads them from the section.
        init_section_header(view, &grown, self.last_output_generation);
        let unmap_new = || {
            let address = MEMORY_MAPPED_VIEW_ADDRESS {
                Value: view as *mut _,
            };
            unsafe {
                UnmapViewOfFile(address);
            }
        };
        // Duplicate the section into the worker process; it maps the value the
        // grow message carries. Uses the worker's own process handle, so a path
        // the worker re-opens (a TOCTOU surface) is never handed over.
        let Some(process) = self.process.as_ref() else {
            unmap_new();
            return Err(self.invalidate(
                "grow_section_failed",
                format!("frame {frame_index} grow has no worker process handle"),
                true,
                POST_TERMINATION_COLLECT_TIMEOUT,
            ));
        };
        let worker_process = match process.duplicated_process_handle() {
            Ok(handle) => handle,
            Err(error) => {
                unmap_new();
                return Err(self.invalidate(
                    "grow_section_failed",
                    format!("frame {frame_index} grow could not open the worker process: {error}"),
                    true,
                    POST_TERMINATION_COLLECT_TIMEOUT,
                ));
            }
        };
        let mut duplicated: HANDLE = null_mut();
        let dup_ok = unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                section.raw(),
                worker_process as HANDLE,
                &mut duplicated,
                0,
                0, // not inheritable
                DUPLICATE_SAME_ACCESS,
            )
        };
        unsafe {
            CloseHandle(worker_process as HANDLE);
        }
        if dup_ok == 0 {
            unmap_new();
            return Err(self.invalidate(
                "grow_section_failed",
                format!("frame {frame_index} grow could not duplicate the section into the worker"),
                true,
                POST_TERMINATION_COLLECT_TIMEOUT,
            ));
        }
        // Hand the duplicated handle and new capacity to the worker, then swap in
        // the broker-side section. A send failure invalidates; the duplicated
        // handle is left with the worker, which is being torn down.
        let grow_message = format!(
            "{{\"v\":1,\"type\":\"grow\",\"section_handle\":\"{}\",\
             \"output_capacity_width\":{width},\"output_capacity_height\":{height}}}",
            duplicated as usize
        );
        if !self.transport.send_message(&grow_message) {
            unmap_new();
            return Err(self.invalidate(
                "request_pipe_closed",
                format!("frame {frame_index} grow could not send the grow message"),
                true,
                POST_TERMINATION_COLLECT_TIMEOUT,
            ));
        }
        self.transport.adopt_section(section, view, section_bytes);
        self.geometry = grown;
        Ok(())
    }
}
