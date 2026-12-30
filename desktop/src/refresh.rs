//! Per-window monitor refresh rate in millihertz.
//!
//! The window's current monitor is found with `MonitorFromWindow`. Its active
//! Display Configuration path (matched by the source's GDI device name) gives
//! the exact rational refresh rate, including fractional rates such as
//! 59.94 Hz or 119.88 Hz. `EnumDisplaySettingsW` is only the fallback, and
//! 60 Hz is the last resort when Windows cannot provide a rate.
//!
//! Results are cached per window together with the monitor they were resolved
//! for. Moving a window to another monitor invalidates the entry immediately;
//! same-monitor mode changes are picked up after a short recheck interval. No
//! process-wide display settings are changed and no WMI/COM service is used.

use std::{
    cell::RefCell,
    collections::HashMap,
    mem::size_of,
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::{HWND, LUID},
    Graphics::Gdi::{
        EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromWindow, DEVMODEW, ENUM_CURRENT_SETTINGS,
        HMONITOR, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
    },
};

const DEFAULT_MILLIHZ: u32 = 60_000;
/// How long a resolved window/monitor rate is trusted before querying Windows
/// again. The hot path still checks `MonitorFromWindow`, so a window dragged to
/// another monitor updates immediately; only a mode change on the same
/// monitor waits for this interval.
const RECHECK_INTERVAL: Duration = Duration::from_secs(1);
const QUERY_ATTEMPTS: usize = 4;
const MAX_CACHED_WINDOWS: usize = 64;

const QDC_ONLY_ACTIVE_PATHS: u32 = 2;
const ERROR_SUCCESS: u32 = 0;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME: i32 = 1;
const CCHDEVICENAME: usize = 32;

/// `DISPLAYCONFIG_RATIONAL`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Rational {
    numerator: u32,
    denominator: u32,
}

/// `DISPLAYCONFIG_PATH_SOURCE_INFO`.
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct DisplayConfigPathSourceInfo {
    adapter_id: LUID,
    id: u32,
    mode_info_idx: u32,
    status_flags: u32,
}

/// `DISPLAYCONFIG_PATH_TARGET_INFO`.
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct DisplayConfigPathTargetInfo {
    adapter_id: LUID,
    id: u32,
    mode_info_idx: u32,
    output_technology: i32,
    rotation: i32,
    scaling: i32,
    refresh_rate: Rational,
    scan_line_ordering: i32,
    target_available: i32,
    status_flags: u32,
}

/// `DISPLAYCONFIG_PATH_INFO`.
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct DisplayConfigPathInfo {
    source_info: DisplayConfigPathSourceInfo,
    target_info: DisplayConfigPathTargetInfo,
    flags: u32,
}

/// `DISPLAYCONFIG_MODE_INFO`: only its size and alignment are needed because
/// its contents are not consumed, but QueryDisplayConfig requires valid space
/// for every mode it reports.
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct DisplayConfigModeInfo {
    info_type: i32,
    id: u32,
    adapter_id: LUID,
    data: [u64; 6],
}

/// `DISPLAYCONFIG_DEVICE_INFO_HEADER`.
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct DisplayConfigDeviceInfoHeader {
    kind: i32,
    size: u32,
    adapter_id: LUID,
    id: u32,
}

/// `DISPLAYCONFIG_SOURCE_DEVICE_NAME`.
#[repr(C)]
#[derive(Clone, Copy)]
struct DisplayConfigSourceDeviceName {
    header: DisplayConfigDeviceInfoHeader,
    view_gdi_device_name: [u16; CCHDEVICENAME],
}

// Layout checks for the raw Display Configuration ABI.
const _: () = assert!(size_of::<Rational>() == 8);
const _: () = assert!(size_of::<DisplayConfigPathInfo>() == 72);
const _: () = assert!(size_of::<DisplayConfigModeInfo>() == 64);
const _: () = assert!(size_of::<DisplayConfigDeviceInfoHeader>() == 20);
const _: () = assert!(size_of::<DisplayConfigSourceDeviceName>() == 84);

#[link(name = "user32")]
extern "system" {
    fn GetDisplayConfigBufferSizes(
        flags: u32,
        num_path_array_elements: *mut u32,
        num_mode_info_array_elements: *mut u32,
    ) -> u32;
    fn QueryDisplayConfig(
        flags: u32,
        num_path_array_elements: *mut u32,
        path_array: *mut DisplayConfigPathInfo,
        num_mode_info_array_elements: *mut u32,
        mode_info_array: *mut DisplayConfigModeInfo,
        current_topology_id: *mut u32,
    ) -> u32;
    fn DisplayConfigGetDeviceInfo(request_packet: *mut DisplayConfigDeviceInfoHeader) -> i32;
}

/// One active Display Configuration path reduced to the source device name and
/// the target's refresh rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ActiveDisplay {
    source_name: [u16; CCHDEVICENAME],
    rate: Rational,
}

/// Convert a Windows display rational (for example `60000/1001`) to millihertz
/// with nearest-integer rounding. Invalid or non-positive rates are rejected so
/// the caller can try the next fallback.
fn rational_millihz(rate: Rational) -> Option<u32> {
    if rate.denominator == 0 || rate.numerator == 0 {
        return None;
    }
    let numerator = u64::from(rate.numerator) * 1000;
    let denominator = u64::from(rate.denominator);
    let millihz = (numerator * 2 + denominator) / (denominator * 2);
    if millihz == 0 || millihz > u64::from(u32::MAX) {
        None
    } else {
        Some(millihz as u32)
    }
}

/// Convert the whole-Hz value returned by `EnumDisplaySettingsW`.
fn hz_millihz(hz: u32) -> Option<u32> {
    if hz == 0 {
        None
    } else {
        hz.checked_mul(1000)
    }
}

/// Length of a NUL-terminated fixed-size wide string.
fn wide_len(text: &[u16]) -> usize {
    text.iter().position(|&unit| unit == 0).unwrap_or(text.len())
}

fn ascii_upper(unit: u16) -> u16 {
    if (b'a' as u16..=b'z' as u16).contains(&unit) {
        unit - (b'a' - b'A') as u16
    } else {
        unit
    }
}

/// GDI device names such as `\\.\DISPLAY1` are compared case-insensitively.
fn same_device_name(left: &[u16], right: &[u16]) -> bool {
    let left = &left[..wide_len(left)];
    let right = &right[..wide_len(right)];
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(&a, &b)| ascii_upper(a) == ascii_upper(b))
}

/// Pick the refresh rate for the monitor whose GDI source device name matches.
fn matching_rate(device_name: &[u16], active: &[ActiveDisplay]) -> Option<u32> {
    active
        .iter()
        .filter(|display| same_device_name(&display.source_name, device_name))
        .find_map(|display| rational_millihz(display.rate))
}

/// Resolve a rate from the active Display Configuration paths, else the legacy
/// current display setting, else the 60 Hz default.
fn choose_millihz(
    device_name: Option<&[u16]>,
    active: Option<&[ActiveDisplay]>,
    legacy: impl FnOnce() -> Option<u32>,
) -> u32 {
    if let (Some(name), Some(displays)) = (device_name, active) {
        if let Some(rate) = matching_rate(name, displays) {
            return rate;
        }
    }
    legacy().unwrap_or(DEFAULT_MILLIHZ)
}

/// Query all active Display Configuration paths and resolve each source's GDI
/// device name. Returns `None` when the Display Configuration API is
/// unavailable.
fn active_displays() -> Option<Vec<ActiveDisplay>> {
    for _ in 0..QUERY_ATTEMPTS {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        // SAFETY: both output pointers refer to live u32 locals.
        let status = unsafe {
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        if path_count == 0 {
            return Some(Vec::new());
        }

        // SAFETY: the all-zero bit pattern is valid for these plain C structs,
        // and the vectors are sized from the buffer sizes just returned.
        let mut paths = vec![unsafe { std::mem::zeroed::<DisplayConfigPathInfo>() };
            path_count as usize];
        // SAFETY: same as above; zero mode entries are still valid output space.
        let mut modes = vec![unsafe { std::mem::zeroed::<DisplayConfigModeInfo>() };
            mode_count as usize];
        let mode_ptr = if modes.is_empty() {
            std::ptr::null_mut()
        } else {
            modes.as_mut_ptr()
        };

        // SAFETY: the path and mode arrays cover the sizes Windows requested.
        // `current_topology_id` may be NULL. A topology change can make the
        // sizes stale, in which case ERROR_INSUFFICIENT_BUFFER retries.
        let status = unsafe {
            QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                mode_ptr,
                std::ptr::null_mut(),
            )
        };
        if status == ERROR_SUCCESS {
            paths.truncate(path_count as usize);
            return Some(paths.iter().filter_map(active_display).collect());
        }
        if status != ERROR_INSUFFICIENT_BUFFER {
            return None;
        }
    }
    None
}

fn active_display(path: &DisplayConfigPathInfo) -> Option<ActiveDisplay> {
    let mut request = DisplayConfigSourceDeviceName {
        header: DisplayConfigDeviceInfoHeader {
            kind: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size: size_of::<DisplayConfigSourceDeviceName>() as u32,
            adapter_id: path.source_info.adapter_id,
            id: path.source_info.id,
        },
        view_gdi_device_name: [0; CCHDEVICENAME],
    };
    // SAFETY: the request header names the exact struct size and the source
    // adapter/id copied from the path returned by QueryDisplayConfig.
    let status = unsafe { DisplayConfigGetDeviceInfo(&mut request.header) };
    if status != 0 {
        return None;
    }
    Some(ActiveDisplay {
        source_name: request.view_gdi_device_name,
        rate: path.target_info.refresh_rate,
    })
}

/// GDI device name of the monitor, or `None` when it cannot be read.
fn monitor_device_name(monitor: HMONITOR) -> Option<[u16; CCHDEVICENAME]> {
    if monitor.is_null() {
        return None;
    }
    // SAFETY: MONITORINFOEXW is a plain C struct and zeroing it is valid.
    let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `MONITORINFOEXW` starts with `MONITORINFO` and cbSize names the
    // extended struct, as GetMonitorInfoW requires.
    let ok = unsafe { GetMonitorInfoW(monitor, &mut info.monitorInfo) };
    if ok == 0 || wide_len(&info.szDevice) == 0 {
        return None;
    }
    Some(info.szDevice)
}

/// Fallback: current mode reported by `EnumDisplaySettingsW` in whole Hz.
fn enum_display_millihz(device_name: Option<&[u16]>) -> Option<u32> {
    // SAFETY: DEVMODEW is a plain C struct; only dmSize is an input and the
    // rest is filled by EnumDisplaySettingsW for ENUM_CURRENT_SETTINGS.
    let mut mode: DEVMODEW = unsafe { std::mem::zeroed() };
    mode.dmSize = size_of::<DEVMODEW>() as u16;
    let name = match device_name {
        Some(name) if wide_len(name) != 0 => name.as_ptr(),
        _ => std::ptr::null(),
    };
    // SAFETY: `name` is a NUL-terminated device string from MONITORINFOEXW, or
    // NULL for the primary display; `mode` is a live DEVMODEW with dmSize set.
    let ok = unsafe { EnumDisplaySettingsW(name, ENUM_CURRENT_SETTINGS, &mut mode) };
    if ok == 0 {
        return None;
    }
    hz_millihz(mode.dmDisplayFrequency)
}

fn resolve_millihz(monitor: HMONITOR) -> u32 {
    let device_name = monitor_device_name(monitor);
    let active = if device_name.is_some() {
        active_displays()
    } else {
        None
    };
    let legacy = || enum_display_millihz(device_name.as_ref().map(|name| &name[..]));
    choose_millihz(
        device_name.as_ref().map(|name| &name[..]),
        active.as_deref(),
        legacy,
    )
}

#[derive(Clone, Copy, Debug)]
struct CacheEntry {
    monitor: usize,
    millihz: u32,
    recheck_at: Instant,
}

struct RateCache {
    entries: HashMap<isize, CacheEntry>,
}

impl RateCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    fn get(&self, hwnd: isize, monitor: usize, now: Instant) -> Option<u32> {
        let entry = self.entries.get(&hwnd)?;
        (entry.monitor == monitor && now < entry.recheck_at).then_some(entry.millihz)
    }

    fn insert(&mut self, hwnd: isize, monitor: usize, millihz: u32, now: Instant) {
        if self.entries.len() >= MAX_CACHED_WINDOWS && !self.entries.contains_key(&hwnd) {
            self.entries.retain(|_, entry| now < entry.recheck_at);
            if self.entries.len() >= MAX_CACHED_WINDOWS {
                self.entries.clear();
            }
        }
        self.entries.insert(
            hwnd,
            CacheEntry {
                monitor,
                millihz,
                recheck_at: now + RECHECK_INTERVAL,
            },
        );
    }

    fn lookup_or_resolve(
        &mut self,
        hwnd: isize,
        monitor: usize,
        now: Instant,
        resolve: impl FnOnce() -> u32,
    ) -> u32 {
        if let Some(millihz) = self.get(hwnd, monitor, now) {
            return millihz;
        }
        let millihz = resolve();
        self.insert(hwnd, monitor, millihz, now);
        millihz
    }
}

thread_local! {
    static RATE_CACHE: RefCell<RateCache> = RefCell::new(RateCache::new());
}

/// Refresh rate of the monitor hosting `hwnd`, in millihertz (60 Hz = 60000,
/// 59.94 Hz = 59940, 119.88 Hz = 119880, 144 Hz = 144000).
pub(crate) fn monitor_millihz(hwnd: isize) -> u32 {
    // SAFETY: MonitorFromWindow accepts any HWND value; an invalid window falls
    // back to the monitor nearest the given rectangle under DEFAULTTONEAREST.
    let monitor = unsafe { MonitorFromWindow(hwnd as HWND, MONITOR_DEFAULTTONEAREST) };
    let monitor_key = monitor as usize;
    let now = Instant::now();
    RATE_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.lookup_or_resolve(hwnd, monitor_key, now, || resolve_millihz(monitor))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn wide(text: &str) -> [u16; CCHDEVICENAME] {
        let mut out = [0u16; CCHDEVICENAME];
        for (slot, unit) in out.iter_mut().zip(text.encode_utf16()) {
            *slot = unit;
        }
        out
    }

    fn display(name: &str, numerator: u32, denominator: u32) -> ActiveDisplay {
        ActiveDisplay {
            source_name: wide(name),
            rate: Rational {
                numerator,
                denominator,
            },
        }
    }

    #[test]
    fn rational_rates_keep_fractional_refresh_rates_in_millihz() {
        let rate = |numerator, denominator| {
            rational_millihz(Rational {
                numerator,
                denominator,
            })
        };
        assert_eq!(rate(60, 1), Some(60_000));
        assert_eq!(rate(60000, 1001), Some(59_940));
        assert_eq!(rate(120000, 1001), Some(119_880));
        assert_eq!(rate(144, 1), Some(144_000));
        assert_eq!(rate(144000, 1000), Some(144_000));
        assert_eq!(rate(23976, 1001), Some(23_952));
        assert_eq!(rate(0, 1), None);
        assert_eq!(rate(60, 0), None);
    }

    #[test]
    fn legacy_hz_conversion_rejects_unavailable_rates() {
        assert_eq!(hz_millihz(60), Some(60_000));
        assert_eq!(hz_millihz(144), Some(144_000));
        assert_eq!(hz_millihz(0), None);
    }

    #[test]
    fn matching_source_device_selects_that_monitors_active_path() {
        let active = [
            display(r"\\.\DISPLAY2", 144000, 1000),
            display(r"\\.\DISPLAY1", 120000, 1001),
        ];
        assert_eq!(
            matching_rate(&wide(r"\\.\display1"), &active),
            Some(119_880)
        );
        assert_eq!(matching_rate(&wide(r"\\.\DISPLAY2"), &active), Some(144_000));
        assert_eq!(matching_rate(&wide(r"\\.\DISPLAY3"), &active), None);
    }

    #[test]
    fn invalid_matching_rational_falls_through_to_next_matching_path() {
        let active = [
            display(r"\\.\DISPLAY1", 0, 0),
            display(r"\\.\DISPLAY1", 60000, 1001),
        ];
        assert_eq!(matching_rate(&wide(r"\\.\DISPLAY1"), &active), Some(59_940));
    }

    #[test]
    fn fallback_order_is_active_path_then_enum_display_settings_then_60hz() {
        let monitor = wide(r"\\.\DISPLAY1");
        let active = [display(r"\\.\DISPLAY1", 60000, 1001)];

        let legacy_called = Cell::new(false);
        let rate = choose_millihz(Some(&monitor[..]), Some(&active[..]), || {
            legacy_called.set(true);
            Some(144_000)
        });
        assert_eq!(rate, 59_940);
        assert!(!legacy_called.get());

        let legacy_called = Cell::new(false);
        let rate = choose_millihz(Some(&monitor[..]), Some(&[]), || {
            legacy_called.set(true);
            Some(144_000)
        });
        assert_eq!(rate, 144_000);
        assert!(legacy_called.get());

        assert_eq!(choose_millihz(Some(&monitor[..]), None, || None), 60_000);
        assert_eq!(choose_millihz(None, None, || None), 60_000);
        assert_eq!(choose_millihz(None, None, || Some(59_000)), 59_000);
    }

    #[test]
    fn cache_reuses_per_window_and_monitor_until_recheck() {
        let mut cache = RateCache::new();
        let start = Instant::now();
        let calls = Cell::new(0);
        let hwnd = 0x1234isize;
        let monitor_a = 0x100usize;
        let monitor_b = 0x200usize;

        let first = cache.lookup_or_resolve(hwnd, monitor_a, start, || {
            calls.set(calls.get() + 1);
            60_000
        });
        assert_eq!(first, 60_000);
        assert_eq!(calls.get(), 1);

        // Same window and monitor within the recheck interval: cached.
        let cached = cache.lookup_or_resolve(
            hwnd,
            monitor_a,
            start + Duration::from_millis(500),
            || {
                calls.set(calls.get() + 1);
                144_000
            },
        );
        assert_eq!(cached, 60_000);
        assert_eq!(calls.get(), 1);

        // Moving to another monitor invalidates immediately, even within the
        // recheck interval.
        let moved = cache.lookup_or_resolve(
            hwnd,
            monitor_b,
            start + Duration::from_millis(600),
            || {
                calls.set(calls.get() + 1);
                144_000
            },
        );
        assert_eq!(moved, 144_000);
        assert_eq!(calls.get(), 2);

        // Same monitor after the recheck interval re-queries and sees a mode
        // change.
        let changed = cache.lookup_or_resolve(
            hwnd,
            monitor_b,
            start + Duration::from_millis(600) + RECHECK_INTERVAL,
            || {
                calls.set(calls.get() + 1);
                119_880
            },
        );
        assert_eq!(changed, 119_880);
        assert_eq!(calls.get(), 3);

        // Another window has an independent cache entry.
        let other = cache.lookup_or_resolve(
            0x5678,
            monitor_a,
            start + Duration::from_millis(700),
            || {
                calls.set(calls.get() + 1);
                239_760
            },
        );
        assert_eq!(other, 239_760);
        assert_eq!(calls.get(), 4);
    }
}
