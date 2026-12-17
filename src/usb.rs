//! Finding USB drives and the XPS files on them.

use std::path::{Path, PathBuf};

/// Root paths (e.g. `E:\`) of all drives connected via USB.
/// Includes removable sticks/card readers and USB hard drives that Windows reports as "fixed".
pub fn usb_drives() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        let wide: Vec<u16> = root.encode_utf16().chain([0]).collect();
        let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
        let is_usb = match kind {
            DRIVE_REMOVABLE => true,
            DRIVE_FIXED => is_usb_bus(letter),
            _ => false,
        };
        // Skip the system drive even if it happens to be on USB.
        let is_system = std::env::var("SystemDrive")
            .map(|s| s.eq_ignore_ascii_case(&format!("{letter}:")))
            .unwrap_or(false);
        if is_usb && !is_system {
            out.push(PathBuf::from(root));
        }
    }
    out
}

/// Searches a drive for .xps/.oxps files (recursively, skipping system folders).
pub fn find_xps(root: &Path, found: &mut Vec<PathBuf>) {
    walk(root, 0, found);
}

fn walk(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    const MAX_DEPTH: usize = 12;
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut subdirs = Vec::new();
    let mut files = Vec::new();
    for e in entries.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let path = e.path();
        if ft.is_dir() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name == "system volume information" || name == "$recycle.bin" || name.starts_with('.') {
                continue;
            }
            subdirs.push(path);
        } else if ft.is_file() && super::has_xps_ext(&path) {
            files.push(path);
        }
    }
    files.sort();
    found.extend(files);
    if depth < MAX_DEPTH {
        subdirs.sort();
        for d in subdirs {
            walk(&d, depth + 1, found);
        }
    }
}

/// Asks the storage driver which bus the volume is on.
fn is_usb_bus(letter: char) -> bool {
    let dev: Vec<u16> = format!("\\\\.\\{letter}:").encode_utf16().chain([0]).collect();
    unsafe {
        let h = CreateFileW(dev.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut());
        if h == INVALID_HANDLE_VALUE {
            return false;
        }
        let query = StoragePropertyQuery { property_id: 0, query_type: 0, additional: [0; 4] };
        let mut buf = [0u8; 1024];
        let mut returned = 0u32;
        let ok = DeviceIoControl(
            h,
            IOCTL_STORAGE_QUERY_PROPERTY,
            &query as *const _ as *const _,
            std::mem::size_of::<StoragePropertyQuery>() as u32,
            buf.as_mut_ptr() as *mut _,
            buf.len() as u32,
            &mut returned,
            std::ptr::null_mut(),
        );
        CloseHandle(h);
        // STORAGE_DEVICE_DESCRIPTOR.BusType is a u32 at offset 28; BusTypeUsb = 7.
        ok != 0 && returned >= 32 && u32::from_le_bytes([buf[28], buf[29], buf[30], buf[31]]) == BUS_TYPE_USB
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn lists_usb_drives() {
        println!("USB drives: {:?}", super::usb_drives());
    }
}

#[repr(C)]
struct StoragePropertyQuery {
    property_id: u32,
    query_type: u32,
    additional: [u8; 4],
}

type Handle = *mut core::ffi::c_void;
const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
const BUS_TYPE_USB: u32 = 7;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn CreateFileW(name: *const u16, access: u32, share: u32, sec: *const core::ffi::c_void, disp: u32, flags: u32, template: Handle) -> Handle;
    fn DeviceIoControl(h: Handle, code: u32, inb: *const core::ffi::c_void, inlen: u32, outb: *mut core::ffi::c_void, outlen: u32, ret: *mut u32, ov: *mut core::ffi::c_void) -> i32;
    fn CloseHandle(h: Handle) -> i32;
}
