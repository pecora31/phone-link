use anyhow::{anyhow, Result};
use image::{DynamicImage, GenericImageView};
use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{copy_nonoverlapping, null_mut};
use std::thread;
use std::time::Duration;
use windows_sys::Win32::Foundation::{GlobalFree, HANDLE, POINT};
use windows_sys::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BI_RGB};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
};
use windows_sys::Win32::UI::Shell::DROPFILES;

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;

struct ClipboardGuard;

impl ClipboardGuard {
    fn open() -> Result<Self> {
        for attempt in 0..15 {
            let ok = unsafe { OpenClipboard(null_mut()) };
            if ok != 0 {
                return Ok(Self);
            }
            if attempt < 14 {
                thread::sleep(Duration::from_millis(30));
            }
        }
        Err(anyhow!("Could not open Windows clipboard (locked by another app)"))
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

unsafe fn set_global_clipboard_data(format: u32, bytes: &[u8]) -> Result<()> {
    let hmem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len());
    if hmem.is_null() {
        return Err(anyhow!("GlobalAlloc failed for clipboard"));
    }

    let ptr = GlobalLock(hmem);
    if ptr.is_null() {
        GlobalFree(hmem);
        return Err(anyhow!("GlobalLock failed for clipboard"));
    }

    copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
    GlobalUnlock(hmem);

    let handle: HANDLE = SetClipboardData(format, hmem);
    if handle.is_null() {
        GlobalFree(hmem);
        return Err(anyhow!("SetClipboardData failed for format {format}"));
    }
    Ok(())
}

pub fn set_text(text: &str) -> Result<()> {
    let mut utf16: Vec<u16> = text.encode_utf16().collect();
    utf16.push(0);
    let byte_len = utf16.len() * size_of::<u16>();
    let bytes = unsafe { std::slice::from_raw_parts(utf16.as_ptr() as *const u8, byte_len) };

    let _guard = ClipboardGuard::open()?;
    unsafe {
        if EmptyClipboard() == 0 {
            return Err(anyhow!("EmptyClipboard failed"));
        }
        set_global_clipboard_data(CF_UNICODETEXT, bytes)?;
    }
    Ok(())
}

pub fn set_files<P: AsRef<Path>>(paths: &[P]) -> Result<()> {
    if paths.is_empty() {
        return Err(anyhow!("No file paths provided for clipboard"));
    }

    let dropfiles = DROPFILES {
        pFiles: size_of::<DROPFILES>() as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: 0,
        fWide: 1,
    };

    let mut wide_paths: Vec<u16> = Vec::new();
    for path in paths {
        let abs = std::fs::canonicalize(path.as_ref()).unwrap_or_else(|_| path.as_ref().to_path_buf());
        // Strip \\?\ verbatim prefix if present so Explorer & chat apps handle paths cleanly
        let cleaned = strip_verbatim_prefix(&abs);
        wide_paths.extend(OsStr::new(&cleaned).encode_wide());
        wide_paths.push(0);
    }
    wide_paths.push(0);

    let header_bytes = unsafe {
        std::slice::from_raw_parts(
            (&dropfiles as *const DROPFILES) as *const u8,
            size_of::<DROPFILES>(),
        )
    };
    let path_bytes = unsafe {
        std::slice::from_raw_parts(
            wide_paths.as_ptr() as *const u8,
            wide_paths.len() * size_of::<u16>(),
        )
    };

    let mut payload = Vec::with_capacity(header_bytes.len() + path_bytes.len());
    payload.extend_from_slice(header_bytes);
    payload.extend_from_slice(path_bytes);

    let _guard = ClipboardGuard::open()?;
    unsafe {
        if EmptyClipboard() == 0 {
            return Err(anyhow!("EmptyClipboard failed"));
        }
        set_global_clipboard_data(CF_HDROP, &payload)?;
    }
    Ok(())
}

pub fn set_image(img: &DynamicImage) -> Result<()> {
    let (width, height) = img.dimensions();
    if width == 0 || height == 0 {
        return Err(anyhow!("Image has zero dimensions"));
    }

    let rgba = img.to_rgba8();
    let header_size = size_of::<BITMAPINFOHEADER>();
    let pixel_bytes_len = (width as usize) * (height as usize) * 4;

    let header = BITMAPINFOHEADER {
        biSize: header_size as u32,
        biWidth: width as i32,
        biHeight: height as i32, // positive = bottom-up DIB (universally compatible)
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        biSizeImage: pixel_bytes_len as u32,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };

    let mut payload = Vec::with_capacity(header_size + pixel_bytes_len);
    let header_bytes = unsafe {
        std::slice::from_raw_parts((&header as *const BITMAPINFOHEADER) as *const u8, header_size)
    };
    payload.extend_from_slice(header_bytes);

    // Write rows bottom-up, BGRA order, compositing transparent pixels over white
    for y in (0..height).rev() {
        for x in 0..width {
            let p = rgba.get_pixel(x, y).0;
            let a = p[3] as u16;
            let (r, g, b) = if a == 255 {
                (p[0], p[1], p[2])
            } else {
                let inv = 255 - a;
                (
                    ((p[0] as u16 * a + 255 * inv) / 255) as u8,
                    ((p[1] as u16 * a + 255 * inv) / 255) as u8,
                    ((p[2] as u16 * a + 255 * inv) / 255) as u8,
                )
            };
            payload.push(b);
            payload.push(g);
            payload.push(r);
            payload.push(255);
        }
    }

    let _guard = ClipboardGuard::open()?;
    unsafe {
        if EmptyClipboard() == 0 {
            return Err(anyhow!("EmptyClipboard failed"));
        }
        set_global_clipboard_data(CF_DIB, &payload)?;
    }
    Ok(())
}

fn strip_verbatim_prefix(path: &Path) -> String {
    let s = path.to_string_lossy();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        s.to_string()
    }
}
