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
    pub rgba: Vec<u8>,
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

    pub fn image(&self, params: &Value, previous: &mut Option<Bitmap>) -> Option<Bitmap> {
        if params["bloodSurface"].as_str()? != self.key {
            return None;
        }
        let w = usize::try_from(params["width"].as_u64()?).ok()?;
        let h = usize::try_from(params["height"].as_u64()?).ok()?;
        if !(1..=LIMIT).contains(&w) || !(1..=LIMIT).contains(&h) {
            return None;
        }
        // SAFETY: bounded by the mapped byte count. Materialize owned pixels
        // synchronously, before sending the screencast acknowledgement.
        let rgba = unsafe { std::slice::from_raw_parts(self.view.Value.cast::<u8>(), w * h * 4) };
        let mut pixels = previous.take().map(|b| b.rgba).unwrap_or_default();
        pixels.clear();
        pixels.extend_from_slice(rgba);
        Some(Bitmap {
            size: [w, h],
            rgba: pixels,
        })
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
    match info.color_type {
        png::ColorType::Rgba => Some(Bitmap { size, rgba: buf }),
        png::ColorType::Rgb => Some(Bitmap {
            size,
            rgba: buf
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect(),
        }),
        _ => None,
    }
}
