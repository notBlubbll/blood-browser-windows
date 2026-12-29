//! Decode the checked-in Skia coverage masks; Blood owns the GPU textures.
const MASKS: &[u8] = include_bytes!("../chromium/masks.bin");

fn mask(name: &[u8], dpi: u64) -> Option<(usize, &'static [u8])> {
    let mut data = MASKS;
    let mut best = None;
    let mut distance = u64::MAX;
    while !data.is_empty() {
        let header = data.get(..19)?;
        let end = header.iter().position(|&b| b == 0)?;
        let scale = u16::from_le_bytes([header[16], header[17]]);
        let n = usize::from(header[18]);
        let len = n * n;
        data = &data[19..];
        let delta = dpi.abs_diff(u64::from(scale));
        if &header[..end] == name && delta <= distance {
            distance = delta;
            best = Some((n, data.get(..len)?));
            if delta == 0 {
                break;
            }
        }
        data = data.get(len..)?;
    }
    best
}

/// # Safety
/// The caller supplies non-overlapping Blood slices valid for `len` and `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn shell_icon(
    name: *const u8,
    len: usize,
    dpi: u64,
    color: u32,
    dst: *mut u8,
    cap: usize,
) -> usize {
    if name.is_null() || dst.is_null() {
        return 0;
    }
    let name = unsafe { std::slice::from_raw_parts(name, len) };
    let Some((side, alpha)) = mask(name, dpi) else {
        return 0;
    };
    if cap < alpha.len() * 4 {
        return 0;
    }
    let rgba = unsafe { std::slice::from_raw_parts_mut(dst, alpha.len() * 4) };
    let [_, r, g, b] = color.to_be_bytes();
    for (pixel, &a) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(alpha) {
        *pixel = [r, g, b, a];
    }
    side
}

#[test]
fn icon_scale_and_coverage() {
    for (name, size) in [("back", 20), ("favicon", 16), ("close", 16), ("exit", 10)] {
        for dpi in [96, 192, 384] {
            let (n, alpha) = mask(name.as_bytes(), dpi).unwrap();
            assert_eq!(n, size * dpi as usize / 96);
            assert!(alpha.iter().any(|&a| a > 0) && alpha.contains(&0));
        }
    }
}
