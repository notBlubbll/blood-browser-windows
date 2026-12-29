use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;
use windows_sys::Win32::{
    Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, INVALID_HANDLE_VALUE},
    System::Memory::{
        CreateFileMappingA, MapViewOfFile, UnmapViewOfFile, FILE_MAP_READ,
        MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
    },
};

pub const LIMIT: usize = 4096;
const CAPACITY: usize = LIMIT * LIMIT * 4;

pub struct Bitmap {
    pub size: [usize; 2],
    pub pixels: Option<Pixels>,
}

/// Stationary physical rows excluded from `scrollRows` motion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scroll {
    pub top_rows: usize,
    pub bottom_rows: usize,
}

/// An engine-authoritative scroll offset relative to `base_frame_id`.
/// `scroll_rows` follows the shared-memory sign convention: positive moves
/// existing pixels up (scrolling towards the bottom of the page).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollPreview {
    pub base_frame_id: u64,
    pub scroll_rows: i64,
    pub top_rows: usize,
    pub bottom_rows: usize,
}

/// Result of parsing an engine `Blood.scrollPreview` notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewUpdate {
    Apply(ScrollPreview),
    Clear,
}

pub enum Pixels {
    Shared { session_id: u64 },
    Png(Vec<u8>),
}

// Each activation gets a fresh mapping. The renderer writes one frame and
// waits for the UI's acknowledgement before reusing its storage.
pub struct Surface {
    pub key: String,
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

impl Surface {
    pub fn new() -> Option<Self> {
        if std::env::var_os("BLOOD_DESKTOP_PNG").is_some() {
            return None;
        }
        let key = crate::engine::nonce();
        let name = format!("Local\\BloodFrame-{key}\0");
        // SAFETY: name is NUL terminated. Never accept a pre-existing mapping.
        unsafe {
            let handle = CreateFileMappingA(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                CAPACITY as u32,
                name.as_ptr(),
            );
            if handle.is_null() {
                return None;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(handle);
                return None;
            }
            let view = MapViewOfFile(handle, FILE_MAP_READ, 0, 0, CAPACITY);
            if view.Value.is_null() {
                CloseHandle(handle);
                return None;
            }
            Some(Self { key, handle, view })
        }
    }

    pub fn image(&self, params: &Value) -> Option<Bitmap> {
        if params["bloodSurface"].as_str()? != self.key {
            return None;
        }
        let w = usize::try_from(params["width"].as_u64()?).ok()?;
        let h = usize::try_from(params["height"].as_u64()?).ok()?;
        if !(1..=LIMIT).contains(&w) || !(1..=LIMIT).contains(&h) {
            return None;
        }
        Some(Bitmap {
            size: [w, h],
            pixels: Some(Pixels::Shared {
                session_id: params["sessionId"].as_u64()?,
            }),
        })
    }

    // Keep the slice inside the call: the caller acknowledges the frame
    // immediately afterwards, allowing the renderer to reuse the mapping.
    pub fn read<T>(&self, len: usize, copy: impl FnOnce(&[u8]) -> T) -> T {
        assert!(len <= CAPACITY);
        // SAFETY: the live mapping covers CAPACITY bytes; the renderer has
        // completed the write and is waiting for Page.screencastFrameAck.
        copy(unsafe { std::slice::from_raw_parts(self.view.Value.cast::<u8>(), len) })
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: these are the two owned resources acquired in new().
        unsafe {
            UnmapViewOfFile(self.view);
            CloseHandle(self.handle);
        }
    }
}

pub fn png_frame(params: &Value) -> Option<Bitmap> {
    let bytes = STANDARD.decode(params["data"].as_str()?).ok()?;
    let mut reader = png::Decoder::new(bytes.as_slice()).read_info().ok()?;
    if reader.info().width > LIMIT as u32 || reader.info().height > LIMIT as u32 {
        return None;
    }
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let size = [info.width as usize, info.height as usize];
    if info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        _ => return None,
    };
    Some(Bitmap {
        size,
        pixels: Some(Pixels::Png(rgba)),
    })
}
