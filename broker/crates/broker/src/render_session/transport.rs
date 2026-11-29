//! Owned Windows handles, inheritable pipes, and JSON message framing.

use super::protocol::MAX_MESSAGE_BYTES;
use super::shared_memory::SessionTransport;
use std::io;
use std::mem::size_of;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::Pipes::CreatePipe;

pub(super) struct OwnedHandle(HANDLE);
impl OwnedHandle {
    pub(super) fn new(value: HANDLE) -> io::Result<Self> {
        if value.is_null() || value == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(value))
        }
    }
    pub(super) fn raw(&self) -> HANDLE {
        self.0
    }
    pub(super) fn close_now(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
            self.0 = null_mut();
        }
    }
    pub(super) fn take(mut self) -> HANDLE {
        let value = self.0;
        self.0 = null_mut();
        value
    }
}
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        self.close_now();
    }
}

pub(super) fn inheritable_security() -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: null_mut(),
        bInheritHandle: 1,
    }
}

pub(super) fn inheritable_pipe(broker_end_is_read: bool) -> io::Result<(OwnedHandle, OwnedHandle)> {
    let mut read: HANDLE = null_mut();
    let mut write: HANDLE = null_mut();
    let mut security = inheritable_security();
    if unsafe { CreatePipe(&mut read, &mut write, &mut security, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let read = OwnedHandle::new(read)?;
    let write = OwnedHandle::new(write)?;
    // Only the child-side end stays inheritable, matching windows_process.rs.
    let broker_end = if broker_end_is_read {
        read.raw()
    } else {
        write.raw()
    };
    if unsafe { SetHandleInformation(broker_end, HANDLE_FLAG_INHERIT, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((read, write))
}

pub(super) fn read_exact_handle(handle: HANDLE, destination: &mut [u8]) -> bool {
    let mut collected = 0usize;
    while collected < destination.len() {
        let mut read = 0u32;
        let ok = unsafe {
            ReadFile(
                handle,
                destination[collected..].as_mut_ptr(),
                (destination.len() - collected) as u32,
                &mut read,
                null_mut(),
            )
        };
        if ok == 0 || read == 0 {
            return false;
        }
        collected += read as usize;
    }
    true
}

fn write_all_handle(handle: HANDLE, source: &[u8]) -> bool {
    let mut sent = 0usize;
    while sent < source.len() {
        let mut written = 0u32;
        let ok = unsafe {
            WriteFile(
                handle,
                source[sent..].as_ptr(),
                (source.len() - sent) as u32,
                &mut written,
                null_mut(),
            )
        };
        if ok == 0 || written == 0 {
            return false;
        }
        sent += written as usize;
    }
    true
}

impl SessionTransport {
    pub(super) fn send_message(&mut self, payload: &str) -> bool {
        let Some(request_write) = self.request_write.as_ref() else {
            return false;
        };
        if payload.is_empty() || payload.len() > MAX_MESSAGE_BYTES {
            return false;
        }
        let prefix = (payload.len() as u32).to_le_bytes();
        write_all_handle(request_write.raw(), &prefix)
            && write_all_handle(request_write.raw(), payload.as_bytes())
    }

    pub(super) fn close_request_pipe(&mut self) {
        self.request_write = None;
    }
}
