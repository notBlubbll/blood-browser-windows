//! Track which rows of the page are resident in each Blood UI texture.
//! The GPU samples these disjoint slices in a single frame, without having
//! to download or re-upload the parts that moved.
//!
//! Engine-certified scrolls may designate stationary top/bottom rows
//! (`scrollTopRows`/`scrollBottomRows`). Retained texture rows outside the
//! viewport are kept as a rolling overscan window so an authoritative
//! `Blood.scrollPreview` can be composited on the GPU before the next frame
//! arrives. Previews never replace authoritative rows: the next `Blood.frame`
//! rebuilds from the authoritative base and always wins. Offscreen slices
//! farthest from the viewport are recycled first to stay within the two-frame
//! texture budget, and fragmented visible bands are compacted into a bounded
//! upload instead of forcing a complete frame rebuild.

use crate::surface::Scroll;

// 1 is the original page, 2..27 are Chromium icons. Keep the number of
// draws and total retained texture bytes bounded, even for one-pixel edits.
const PATCHES: std::ops::Range<u32> = 28..60;
const MAX_BANDS: usize = 32;
const MAX_SLICES: usize = 64;
// Live page slices plus stale slots retained for reuse stay within two RGBA8
// frames. The pinned D3D12 backend already waits for the GPU and frees the
// previous texture when a slot is overwritten, so released slots are retained
// instead of triggering a synchronous clear on every frame.
const TEXTURE_FRAMES: usize = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Band {
    pub slot: u32,
    pub y: usize,
    pub rows: usize,
    source: usize,
    height: usize,
}

impl Band {
    // Four 13-bit values (0..8192) and a 6-bit external slot.
    pub fn pack(self) -> u64 {
        self.slot as u64
            | (self.y as u64) << 6
            | (self.rows as u64) << 19
            | (self.source as u64) << 32
            | (self.height as u64) << 45
    }

    // The Blood UI draw path omits band UV metadata when only one page image
    // is submitted, so a lone band must cover the complete original texture.
    fn is_full_page(self, height: usize) -> bool {
        self.slot == 1
            && self.y == 0
            && self.rows == height
            && self.source == 0
            && self.height == height
    }
}

/// A contiguous run of texture rows mapped onto the current frame. `y` is
/// signed so rows retained outside the viewport remain usable as overscan.
/// `fixed` marks stationary overlay rows; moving rows can pass underneath
/// them when scrolling and emerge again when scrolling back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Slice {
    slot: u32,
    y: i64,
    source: usize,
    rows: usize,
    height: usize,
    fixed: bool,
}

impl Slice {
    fn end(self) -> i64 {
        self.y + self.rows as i64
    }

    fn texture_row(self, row: i64) -> usize {
        self.source + (row - self.y) as usize
    }
}

fn slots(slices: &[Slice]) -> u64 {
    slices.iter().fold(0, |mask, s| mask | (1 << s.slot))
}

fn resident_rows(slices: &[Slice]) -> usize {
    let mut mask = 0u64;
    let mut rows = 0usize;
    for s in slices {
        if mask & (1u64 << s.slot) == 0 {
            mask |= 1u64 << s.slot;
            rows += s.height;
        }
    }
    rows
}

fn merge_slices(mut slices: Vec<Slice>) -> Vec<Slice> {
    slices.sort_by_key(|s| (s.fixed, s.y, s.slot, s.source));
    let mut out: Vec<Slice> = Vec::with_capacity(slices.len());
    for s in slices {
        if s.rows == 0 {
            continue;
        }
        if let Some(last) = out.last_mut() {
            if last.fixed == s.fixed
                && last.slot == s.slot
                && last.height == s.height
                && last.y + last.rows as i64 == s.y
                && last.source + last.rows == s.source
            {
                last.rows += s.rows;
                continue;
            }
        }
        out.push(s);
    }
    out
}

fn merge_bands(bands: Vec<Band>) -> Vec<Band> {
    let mut out: Vec<Band> = Vec::with_capacity(bands.len());
    for b in bands {
        if b.rows == 0 {
            continue;
        }
        if let Some(last) = out.last_mut() {
            if last.slot == b.slot
                && last.height == b.height
                && last.y + last.rows == b.y
                && last.source + last.rows == b.source
            {
                last.rows += b.rows;
                continue;
            }
        }
        out.push(b);
    }
    out
}

/// Append the parts of `slice` outside `[lo, hi)`.
fn clip_out(out: &mut Vec<Slice>, slice: Slice, lo: i64, hi: i64) {
    if slice.rows == 0 {
        return;
    }
    if slice.end() <= lo || slice.y >= hi {
        out.push(slice);
        return;
    }
    if slice.y < lo {
        let rows = (lo - slice.y) as usize;
        if rows > 0 {
            out.push(Slice { rows, ..slice });
        }
    }
    if slice.end() > hi {
        let skip = (hi - slice.y).max(0) as usize;
        let rows = slice.rows.saturating_sub(skip);
        if rows > 0 {
            out.push(Slice {
                y: slice.y + skip as i64,
                source: slice.source + skip,
                rows,
                ..slice
            });
        }
    }
}

/// The same texture row must never be mapped twice with different geometry,
/// and no two slices in one layer may claim the same frame row.
fn slices_consistent(slices: &[Slice]) -> bool {
    for s in slices {
        if s.rows == 0 || s.source + s.rows > s.height || s.height == 0 {
            return false;
        }
    }
    for fixed in [false, true] {
        let mut intervals: Vec<(i64, i64)> = slices
            .iter()
            .filter(|s| s.fixed == fixed)
            .map(|s| (s.y, s.end()))
            .collect();
        intervals.sort();
        if intervals.windows(2).any(|pair| pair[1].0 < pair[0].1) {
            return false;
        }
    }
    for (i, a) in slices.iter().enumerate() {
        for b in &slices[i + 1..] {
            if a.slot == b.slot && a.source < b.source + b.rows && b.source < a.source + a.rows {
                return false;
            }
        }
    }
    true
}

fn add_visible(out: &mut Vec<Band>, slice: Slice, lo: i64, hi: i64, h: i64) {
    let start = slice.y.max(lo).max(0);
    let end = slice.end().min(hi).min(h);
    if end <= start {
        return;
    }
    out.push(Band {
        slot: slice.slot,
        y: start as usize,
        rows: (end - start) as usize,
        source: slice.texture_row(start),
        height: slice.height,
    });
}

/// Build the visible, sorted, gap-free band list the Blood UI draws, without
/// enforcing the draw budget. Returns `None` when the slices do not cover every
/// visible row exactly once or name an invalid texture range.
fn collect_bands(slices: &[Slice], scroll: Scroll, h: usize) -> Option<Vec<Band>> {
    if h == 0 {
        return Some(Vec::new());
    }
    let top = scroll.top_rows as i64;
    let bottom = scroll.bottom_rows as i64;
    let hi = h as i64;
    if top < 0 || bottom < 0 || top + bottom >= hi {
        return None;
    }
    let moving_lo = top;
    let moving_hi = hi - bottom;
    let mut bands = Vec::new();
    for s in slices {
        if s.fixed {
            add_visible(&mut bands, *s, 0, moving_lo, hi);
            add_visible(&mut bands, *s, moving_hi, hi, hi);
        } else {
            add_visible(&mut bands, *s, moving_lo, moving_hi, hi);
        }
    }
    bands.sort_by_key(|b| (b.y, b.slot, b.source));
    let bands = merge_bands(bands);
    let mut cursor = 0usize;
    for b in &bands {
        if b.y != cursor
            || b.rows == 0
            || b.source.checked_add(b.rows)? > b.height
        {
            return None;
        }
        cursor += b.rows;
    }
    if cursor != h {
        return None;
    }
    Some(bands)
}

/// Apply the UI's draw budget and the single-band UV workaround.
fn finalize_bands(mut bands: Vec<Band>, h: usize) -> Option<Vec<Band>> {
    if h == 0 {
        return Some(Vec::new());
    }
    if bands.len() > MAX_BANDS {
        return None;
    }
    if bands.len() == 1 && !bands[0].is_full_page(h) {
        let b = bands[0];
        if b.rows < 2 {
            return None;
        }
        let first = b.rows / 2;
        bands = vec![
            Band {
                rows: first,
                ..b
            },
            Band {
                y: b.y + first,
                rows: b.rows - first,
                source: b.source + first,
                ..b
            },
        ];
    }
    if bands.len() > MAX_BANDS {
        return None;
    }
    Some(bands)
}

/// Build the visible, sorted, gap-free band list the Blood UI draws. Returns
/// `None` when the slices do not cover every visible row exactly once or when
/// they cannot be represented within the UI's draw budget.
fn export_bands(slices: &[Slice], scroll: Scroll, h: usize) -> Option<Vec<Band>> {
    let bands = collect_bands(slices, scroll, h)?;
    finalize_bands(bands, h)
}

fn interval_distance(a: i64, b: i64, lo: i64, hi: i64) -> i64 {
    if b <= lo {
        (lo - b).max(1)
    } else if hi <= a {
        (a - hi).max(1)
    } else {
        0
    }
}

/// Distance in frame rows between a slice and the visible part of the
/// viewport. Zero means the slice contributes visible rows.
fn slice_distance(s: Slice, scroll: Scroll, h: usize) -> i64 {
    let top = scroll.top_rows as i64;
    let bottom = scroll.bottom_rows as i64;
    let hi = h as i64;
    if top < 0 || bottom < 0 || top + bottom >= hi {
        return 0;
    }
    let moving_hi = hi - bottom;
    if s.fixed {
        let mut best = i64::MAX;
        if top > 0 {
            best = best.min(interval_distance(s.y, s.end(), 0, top));
        }
        if bottom > 0 {
            best = best.min(interval_distance(s.y, s.end(), moving_hi, hi));
        }
        best
    } else {
        interval_distance(s.y, s.end(), top, moving_hi)
    }
}

fn slice_visible(s: Slice, scroll: Scroll, h: usize) -> bool {
    slice_distance(s, scroll, h) == 0
}

/// Drop offscreen overscan until the slice count and active texture rows fit
/// the compositor limits. Visible rows are never evicted; returns `None` when
/// they alone exceed the limits and a larger upload/compaction is required.
fn fit_slices(mut slices: Vec<Slice>, scroll: Scroll, h: usize) -> Option<Vec<Slice>> {
    slices.retain(|s| s.rows > 0);
    let max_rows = h.saturating_mul(TEXTURE_FRAMES);
    loop {
        let over_len = slices.len() > MAX_SLICES;
        let over_rows = resident_rows(&slices) > max_rows;
        if !over_len && !over_rows {
            return Some(slices);
        }
        if over_rows {
            // Evict the whole slot whose slices are farthest from the
            // viewport. A slot with visible rows must stay until an upload
            // covers those rows.
            let mut victim: Option<(i64, usize, u32)> = None;
            let mut considered = 0u64;
            for s in &slices {
                if considered & (1u64 << s.slot) != 0 {
                    continue;
                }
                considered |= 1u64 << s.slot;
                let mut min_distance = i64::MAX;
                for other in slices.iter().filter(|o| o.slot == s.slot) {
                    min_distance = min_distance.min(slice_distance(*other, scroll, h));
                }
                if min_distance == 0 {
                    continue;
                }
                let key = (min_distance, s.height, s.slot);
                if victim.map_or(true, |best| key > best) {
                    victim = Some(key);
                }
            }
            let Some((_, _, slot)) = victim else {
                return None;
            };
            slices.retain(|s| s.slot != slot);
        } else {
            // Only the slice count is over: drop the offscreen slice farthest
            // from the viewport.
            let mut victim: Option<(i64, usize, usize)> = None;
            for (i, s) in slices.iter().enumerate() {
                let distance = slice_distance(*s, scroll, h);
                if distance == 0 {
                    continue;
                }
                let key = (distance, s.rows, i);
                if victim.map_or(true, |best| key > best) {
                    victim = Some(key);
                }
            }
            let Some((_, _, index)) = victim else {
                return None;
            };
            slices.remove(index);
        }
    }
}

/// Add the parts of an uploaded contiguous frame range to the fixed and
/// moving layers.
fn add_upload_slices(
    out: &mut Vec<Slice>,
    upload: Band,
    lo: i64,
    hi: i64,
    scroll: Scroll,
    h: i64,
) {
    let top = scroll.top_rows as i64;
    let moving_hi = h - scroll.bottom_rows as i64;
    let mut push = |layer_lo: i64, layer_hi: i64, fixed: bool| {
        let start = lo.max(layer_lo);
        let end = hi.min(layer_hi);
        if end > start {
            out.push(Slice {
                slot: upload.slot,
                y: start,
                source: (start - lo) as usize,
                rows: (end - start) as usize,
                height: upload.height,
                fixed,
            });
        }
    };
    push(0, top, true);
    push(top, moving_hi, false);
    push(moving_hi, h, true);
}

pub struct Plan {
    /// Visible bands to submit to the Blood UI (authoritative or preview).
    pub bands: Vec<Band>,
    /// The texture rows the Blood UI must read from shared memory, if any.
    pub upload: Band,
    /// Slots that must be explicitly cleared to keep retained page textures
    /// within the two-frame byte budget. Slots not listed here stay allocated
    /// and are reused by later uploads.
    pub release: u64,
    /// Increments whenever the UI must resample bands (frame or preview).
    pub revision: u64,
    upload_pending: bool,
    previewing: bool,
    invalid: bool,
    size: [usize; 2],
    frame: u64,
    frame_id: u64,
    scroll: Scroll,
    /// Authoritative slices of the current frame, including offscreen overscan.
    slices: Vec<Slice>,
    /// Authoritative visible bands, restored when a preview is cancelled.
    base: Vec<Band>,
    /// GPU texture bytes currently held by each external page slot,
    /// including invisible slots retained for reuse.
    slot_bytes: [usize; 64],
    /// Dimensions (width, rows) of each allocated external page texture.
    /// A stale slot with matching dimensions can be overwritten in place
    /// without reallocating the texture.
    slot_dims: [(usize, usize); 64],
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            bands: Vec::new(),
            upload: Band::default(),
            release: 0,
            revision: 0,
            upload_pending: false,
            previewing: false,
            invalid: false,
            size: [0, 0],
            frame: 0,
            frame_id: 0,
            scroll: Scroll::default(),
            slices: Vec::new(),
            base: Vec::new(),
            slot_bytes: [0; 64],
            slot_dims: [(0, 0); 64],
        }
    }
}

impl Plan {
    /// Legacy entry point: no engine frame identifier and no stationary rows.
    pub fn update(&mut self, frame: u64, size: [usize; 2], damage: Option<[i64; 3]>) {
        self.update_certified(frame, frame, size, damage, Scroll::default());
    }

    /// Apply an authoritative engine frame.
    ///
    /// `frame_id` is the engine's frame identifier (`sessionId`); previews
    /// must name this value as their `baseFrameId`.
    pub fn update_certified(
        &mut self,
        frame: u64,
        frame_id: u64,
        size: [usize; 2],
        damage: Option<[i64; 3]>,
        scroll: Scroll,
    ) {
        if self.frame == frame {
            return;
        }
        // An unusable stationary layout falls back to an ordinary full frame.
        let scroll = if scroll.top_rows.saturating_add(scroll.bottom_rows) < size[1] {
            scroll
        } else {
            Scroll::default()
        };
        let partial = !self.invalid
            && self.size == size
            && self.frame.checked_add(1) == Some(frame)
            && damage.is_some_and(|d| self.patch(d, scroll));
        if !partial {
            self.rebuild(size, scroll);
        }
        self.release = self.commit_texture_budget(size);
        self.size = size;
        self.frame = frame;
        self.frame_id = frame_id;
        self.scroll = scroll;
        self.invalid = false;
        self.previewing = false;
        self.base = export_bands(&self.slices, scroll, size[1]).unwrap_or_default();
        self.bands = self.base.clone();
        self.upload_pending = true;
        self.revision = self.revision.wrapping_add(1);
    }

    /// Cancel any preview and require the next frame to be a complete upload.
    /// Physical page slots stay allocated across tab switches, so retained
    /// slot accounting and any pending release mask are preserved.
    pub fn invalidate(&mut self) {
        self.invalid = true;
        let release = self.release;
        self.cancel_preview();
        self.release |= release;
    }

    /// The UI consumed `upload` from shared memory. Until then a preview must
    /// not reference the new frame's texture slot.
    pub fn uploaded(&mut self) {
        self.upload_pending = false;
    }

    pub fn upload_pending(&self) -> bool {
        self.upload_pending
    }

    pub fn previewing(&self) -> bool {
        self.previewing
    }

    pub fn cancel_preview(&mut self) -> bool {
        if !self.previewing {
            return false;
        }
        self.bands = self.base.clone();
        self.previewing = false;
        self.release = 0;
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Whether `preview` with the same arguments would succeed, without
    /// changing the plan. Only unit tests need this query; the controller
    /// applies previews directly.
    #[cfg(test)]
    fn can_preview(
        &self,
        base_frame_id: u64,
        scroll_rows: i64,
        top_rows: usize,
        bottom_rows: usize,
    ) -> bool {
        self.preview_bands_for(base_frame_id, scroll_rows, top_rows, bottom_rows)
            .is_some()
    }

    fn preview_bands_for(
        &self,
        base_frame_id: u64,
        scroll_rows: i64,
        top_rows: usize,
        bottom_rows: usize,
    ) -> Option<Vec<Band>> {
        if base_frame_id == 0
            || base_frame_id != self.frame_id
            || self.frame == 0
            || self.invalid
            || self.upload_pending
            || scroll_rows == 0
            || top_rows != self.scroll.top_rows
            || bottom_rows != self.scroll.bottom_rows
        {
            return None;
        }
        let h = self.size[1];
        if h == 0 || top_rows.saturating_add(bottom_rows) >= h {
            return None;
        }
        let moving = h - top_rows - bottom_rows;
        if scroll_rows.unsigned_abs() > moving as u64 {
            return None;
        }
        let bands = self.preview_bands(scroll_rows)?;
        if bands.is_empty() {
            None
        } else {
            Some(bands)
        }
    }

    /// Composite an engine-authoritative scroll offset on top of the retained
    /// GPU textures without reading shared memory. Only whole-viewport coverage
    /// from already uploaded texture rows is accepted; otherwise the preview is
    /// rejected (and any previous preview is withdrawn) so no stale or missing
    /// rows are ever exposed.
    pub fn preview(
        &mut self,
        base_frame_id: u64,
        scroll_rows: i64,
        top_rows: usize,
        bottom_rows: usize,
    ) -> bool {
        let Some(bands) =
            self.preview_bands_for(base_frame_id, scroll_rows, top_rows, bottom_rows)
        else {
            self.cancel_preview();
            return false;
        };
        self.bands = bands;
        self.previewing = true;
        self.upload_pending = false;
        self.release = 0;
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Translate the retained slice intervals for a preview and export the
    /// visible bands in one interval pass over the bounded slice list. Fixed
    /// slices keep their rows; moving slices shift by `-scroll_rows`. Overlap,
    /// gaps and texture offsets are rejected by `export_bands`.
    fn preview_bands(&self, scroll_rows: i64) -> Option<Vec<Band>> {
        let h = self.size[1];
        if h == 0 {
            return None;
        }
        let mut translated = Vec::with_capacity(self.slices.len());
        for slice in &self.slices {
            if slice.rows == 0 || slice.height == 0 {
                return None;
            }
            if slice.source.checked_add(slice.rows)? > slice.height {
                return None;
            }
            let y = if slice.fixed {
                slice.y
            } else {
                slice.y.checked_sub(scroll_rows)?
            };
            translated.push(Slice { y, ..*slice });
        }
        let bands = export_bands(&translated, self.scroll, h)?;
        if bands.is_empty() {
            None
        } else {
            Some(bands)
        }
    }

    fn rebuild(&mut self, size: [usize; 2], scroll: Scroll) {
        let h = size[1];
        self.upload = Band {
            slot: 1,
            rows: h,
            height: h,
            ..Band::default()
        };
        if h == 0 {
            self.slices.clear();
            return;
        }
        let top = scroll.top_rows.min(h);
        let bottom = scroll.bottom_rows.min(h);
        let mut slices = Vec::new();
        if top + bottom >= h {
            slices.push(Slice {
                slot: 1,
                y: 0,
                source: 0,
                rows: h,
                height: h,
                fixed: false,
            });
        } else {
            if top > 0 {
                slices.push(Slice {
                    slot: 1,
                    y: 0,
                    source: 0,
                    rows: top,
                    height: h,
                    fixed: true,
                });
            }
            let moving = h - top - bottom;
            if moving > 0 {
                slices.push(Slice {
                    slot: 1,
                    y: top as i64,
                    source: top,
                    rows: moving,
                    height: h,
                    fixed: false,
                });
            }
            if bottom > 0 {
                slices.push(Slice {
                    slot: 1,
                    y: (h - bottom) as i64,
                    source: h - bottom,
                    rows: bottom,
                    height: h,
                    fixed: true,
                });
            }
        }
        self.slices = slices;
    }

    /// Prefer a stale slot whose texture already has the requested width and
    /// rows so an async backend can overwrite it in place without a texture
    /// reallocation. Otherwise prefer the largest already-allocated stale slot
    /// so overwriting frees its old texture instead of growing the retained
    /// set. Otherwise take the first never-used patch slot.
    fn free_patch_slot(&self, used: u64, width: usize, rows: usize) -> Option<u32> {
        let mut reuse: Option<(u32, usize)> = None;
        for slot in PATCHES.clone() {
            if used & (1u64 << slot) != 0 {
                continue;
            }
            let bytes = self.slot_bytes[slot as usize];
            if bytes == 0 {
                continue;
            }
            if self.slot_dims[slot as usize] == (width, rows) {
                return Some(slot);
            }
            if reuse.map_or(true, |(_, best)| bytes > best) {
                reuse = Some((slot, bytes));
            }
        }
        if let Some((slot, _)) = reuse {
            return Some(slot);
        }
        PATCHES.clone().find(|&slot| used & (1u64 << slot) == 0)
    }

    /// Record the new upload's texture bytes and return the mask of stale
    /// slots that must be explicitly cleared so all page textures (live plus
    /// retained) stay within `TEXTURE_FRAMES` frames of RGBA8 pixels. Slots
    /// left out of the mask remain allocated and are reused by later uploads.
    fn commit_texture_budget(&mut self, size: [usize; 2]) -> u64 {
        let upload = self.upload;
        if upload.rows > 0 {
            self.slot_bytes[upload.slot as usize] = size[0]
                .saturating_mul(upload.rows)
                .saturating_mul(4);
            self.slot_dims[upload.slot as usize] = (size[0], upload.rows);
        }
        let active = slots(&self.slices);
        let budget = size[0]
            .saturating_mul(size[1])
            .saturating_mul(4)
            .saturating_mul(TEXTURE_FRAMES);
        let mut total = self
            .slot_bytes
            .iter()
            .fold(0usize, |total, &bytes| total.saturating_add(bytes));
        let mut release = 0u64;
        while total > budget {
            let mut victim: Option<(u32, usize)> = None;
            for slot in 1..PATCHES.end {
                if slot != 1 && slot < PATCHES.start {
                    continue;
                }
                if active & (1u64 << slot) != 0 {
                    continue;
                }
                if upload.rows > 0 && slot == upload.slot {
                    continue;
                }
                let bytes = self.slot_bytes[slot as usize];
                if bytes == 0 {
                    continue;
                }
                if victim.map_or(true, |(_, best)| bytes > best) {
                    victim = Some((slot, bytes));
                }
            }
            let Some((slot, bytes)) = victim else {
                break;
            };
            self.slot_bytes[slot as usize] = 0;
            self.slot_dims[slot as usize] = (0, 0);
            total = total.saturating_sub(bytes);
            release |= 1u64 << slot;
        }
        release
    }

    /// Whether assigning `upload` and drawing `slices` stays within the
    /// two-frame texture budget after releasing every stale slot the UI may
    /// explicitly clear.
    fn budget_fits(&self, slices: &[Slice], upload: Band, size: [usize; 2]) -> bool {
        let budget = size[0]
            .saturating_mul(size[1])
            .saturating_mul(4)
            .saturating_mul(TEXTURE_FRAMES);
        let new_bytes = size[0].saturating_mul(upload.rows).saturating_mul(4);
        let old_bytes = if upload.rows > 0 {
            self.slot_bytes[upload.slot as usize]
        } else {
            0
        };
        let mut total = self
            .slot_bytes
            .iter()
            .fold(0usize, |total, &bytes| total.saturating_add(bytes));
        if upload.rows > 0 {
            total = total.saturating_sub(old_bytes).saturating_add(new_bytes);
        }
        if total <= budget {
            return true;
        }
        let active = slots(slices);
        let mut releasable = 0usize;
        for slot in 1..PATCHES.end {
            if slot != 1 && slot < PATCHES.start {
                continue;
            }
            if active & (1u64 << slot) != 0 {
                continue;
            }
            if upload.rows > 0 && slot == upload.slot {
                continue;
            }
            releasable = releasable.saturating_add(self.slot_bytes[slot as usize]);
        }
        total.saturating_sub(releasable) <= budget
    }

    /// Build and validate a candidate slice list: `working` already excludes
    /// the uploaded frame range `[lo, hi)`, which is filled from `slot`.
    fn patched_candidate(
        &self,
        working: &[Slice],
        lo: i64,
        hi: i64,
        slot: u32,
        scroll: Scroll,
        size: [usize; 2],
    ) -> Option<(Vec<Slice>, Band)> {
        let rows = (hi - lo) as usize;
        if rows == 0 {
            return None;
        }
        let upload = Band {
            slot,
            y: lo as usize,
            rows,
            source: 0,
            height: rows,
        };
        let mut next = working.to_vec();
        add_upload_slices(&mut next, upload, lo, hi, scroll, size[1] as i64);
        let next = merge_slices(next);
        if !slices_consistent(&next) {
            return None;
        }
        let fitted = fit_slices(next, scroll, size[1])?;
        if fitted.len() > MAX_SLICES
            || resident_rows(&fitted) > size[1].saturating_mul(TEXTURE_FRAMES)
        {
            return None;
        }
        let bands = export_bands(&fitted, scroll, size[1])?;
        if bands.is_empty() {
            return None;
        }
        if !self.budget_fits(&fitted, upload, size) {
            return None;
        }
        Some((fitted, upload))
    }

    /// Visible bands a candidate would produce, ignoring the draw budget so
    /// the caller can decide which adjacent band to fold into the upload.
    fn probe_bands(
        &self,
        working: &[Slice],
        lo: i64,
        hi: i64,
        slot: u32,
        scroll: Scroll,
        size: [usize; 2],
    ) -> Option<Vec<Band>> {
        let rows = (hi - lo) as usize;
        if rows == 0 {
            return None;
        }
        let upload = Band {
            slot,
            y: lo as usize,
            rows,
            source: 0,
            height: rows,
        };
        let mut next = working.to_vec();
        add_upload_slices(&mut next, upload, lo, hi, scroll, size[1] as i64);
        let next = merge_slices(next);
        collect_bands(&next, scroll, size[1])
    }

    /// Pick the next adjacent visible band to fold into the upload range.
    /// Returns `None` when the range already spans the viewport.
    fn expand_upload(
        &self,
        working: &[Slice],
        lo: i64,
        hi: i64,
        slot: u32,
        scroll: Scroll,
    ) -> Option<(i64, i64)> {
        let h = self.size[1] as i64;
        let bands = self.probe_bands(working, lo, hi, slot, scroll, self.size)?;
        let before = bands
            .iter()
            .copied()
            .rev()
            .find(|b| b.y as i64 + b.rows as i64 == lo);
        let after = bands.iter().copied().find(|b| b.y as i64 == hi);
        let stationary = |b: Band| -> bool {
            let y = b.y as i64;
            let end = y + b.rows as i64;
            let top = scroll.top_rows as i64;
            let bottom = scroll.bottom_rows as i64;
            (top > 0 && end <= top) || (bottom > 0 && y >= h - bottom)
        };
        let pick = match (before, after) {
            (Some(b), Some(a)) => {
                let key_b = (stationary(b), b.rows);
                let key_a = (stationary(a), a.rows);
                if key_b <= key_a {
                    (true, b)
                } else {
                    (false, a)
                }
            }
            (Some(b), None) => (true, b),
            (None, Some(a)) => (false, a),
            (None, None) => return None,
        };
        if pick.0 {
            Some((pick.1.y as i64, hi))
        } else {
            Some((lo, (pick.1.y + pick.1.rows) as i64))
        }
    }

    fn patch(&mut self, [first, count, shift]: [i64; 3], scroll: Scroll) -> bool {
        let h = self.size[1] as i64;
        if h <= 0 {
            return false;
        }
        if !(0..h).contains(&first)
            || !(1..=h - first).contains(&count)
            || count * 4 >= h * 3
        {
            return false;
        }
        if scroll.top_rows != self.scroll.top_rows
            || scroll.bottom_rows != self.scroll.bottom_rows
        {
            return false;
        }
        let top = scroll.top_rows as i64;
        let bottom = scroll.bottom_rows as i64;
        let moving = h - top - bottom;
        if top < 0 || bottom < 0 || moving <= 0 {
            return false;
        }
        let moving_hi = h - bottom;
        if shift != 0 {
            let Some(distance) = shift.checked_abs() else {
                return false;
            };
            if distance > moving {
                return false;
            }
            // The exposed strip is the leading edge of the moving region.
            let strip = if shift > 0 {
                (moving_hi - distance, moving_hi)
            } else {
                (top, top + distance)
            };
            if first > strip.0 || first + count < strip.1 {
                return false;
            }
        }
        let width = self.size[0];
        let height = self.size[1];
        let translated: Vec<Slice> = self
            .slices
            .iter()
            .map(|s| {
                // Stationary rows stay put; moving rows translate, including
                // rows currently retained outside the viewport or under
                // stationary overlays.
                if s.fixed {
                    *s
                } else {
                    Slice {
                        y: s.y - shift,
                        ..*s
                    }
                }
            })
            .collect();

        // The damaged strip is always taken from the authoritative upload.
        // Retained rows are trusted only after the validated scroll shift,
        // never as a substitute for rows the engine marked as newly painted:
        // reused rows could be stale bytes and the compositor cannot compare
        // pixels here.
        //
        // Start with the exposed strip. If it would exceed the band, slice or
        // two-frame limits, grow the upload into adjacent visible bands so the
        // result stays bounded while retaining offscreen overscan.
        let mut lo = first;
        let mut hi = first + count;
        let mut guard = 0usize;
        loop {
            guard += 1;
            if guard > MAX_SLICES * 2 + 8 {
                return false;
            }
            let mut working = Vec::with_capacity(translated.len());
            for s in &translated {
                clip_out(&mut working, *s, lo, hi);
            }
            let rows = (hi - lo) as usize;
            let mut slot = self.free_patch_slot(slots(&working), width, rows);
            if slot.is_none() {
                // Recycle slots held only by offscreen overscan before growing
                // the upload.
                working.retain(|s| slice_visible(*s, scroll, height));
                slot = self.free_patch_slot(slots(&working), width, rows);
            }
            let Some(slot) = slot else {
                if lo == 0 && hi == h {
                    return false;
                }
                // No free slot yet: fold one adjacent visible band into the
                // upload first. Slot 63 is never a page slot, so the probe
                // cannot merge with an existing band.
                let Some((next_lo, next_hi)) =
                    self.expand_upload(&working, lo, hi, 63, scroll)
                else {
                    lo = 0;
                    hi = h;
                    continue;
                };
                lo = next_lo;
                hi = next_hi;
                continue;
            };
            if let Some((next, upload)) =
                self.patched_candidate(&working, lo, hi, slot, scroll, self.size)
            {
                self.slices = next;
                self.upload = upload;
                return true;
            }
            if lo == 0 && hi == h {
                return false;
            }
            let Some((next_lo, next_hi)) =
                self.expand_upload(&working, lo, hi, slot, scroll)
            else {
                lo = 0;
                hi = h;
                continue;
            };
            lo = next_lo;
            hi = next_hi;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_rows_match_a_full_cpu_frame_across_scroll_and_edits() {
        let mut plan = Plan::default();
        let mut textures = vec![vec![]; 64];
        let mut page: Vec<usize> = (0..137).collect();
        for frame in 1..=400 {
            let n = 1 + frame * 13 % 34;
            let (y, shift) = match frame % 4 {
                0 => {
                    page.rotate_left(n);
                    (137 - n, n as i64)
                }
                1 => {
                    page.rotate_right(n);
                    (0, -(n as i64))
                }
                _ => (frame * 17 % 100, 0),
            };
            page[y..y + n].fill(frame + 200);
            plan.update(frame as u64, [83, 137], Some([y as i64, n as i64, shift]));
            for (slot, tex) in textures.iter_mut().enumerate() {
                if plan.release & (1u64 << slot) != 0 {
                    tex.clear();
                }
            }
            let u = plan.upload;
            textures[u.slot as usize] = page[u.y..u.y + u.rows].to_vec();
            let mut actual = Vec::new();
            for b in &plan.bands {
                assert_eq!(b.y, actual.len());
                let tex = &textures[b.slot as usize];
                assert_eq!(tex.len(), b.height);
                actual.extend_from_slice(&tex[b.source..b.source + b.rows]);
            }
            assert_eq!(actual, page);
            assert!(textures.iter().map(Vec::len).sum::<usize>() <= 274);
            if frame == 2 {
                assert_eq!(u.rows, n);
            }
        }
    }

    #[test]
    fn invalid_damage_or_missed_frames_rebuild_the_base() {
        let mut p = Plan::default();
        p.update(1, [80, 60], None);
        for (frame, damage) in [(2, [10, 4, 4]), (3, [0, i64::MAX, 0]), (5, [20, 2, 0])] {
            p.update(frame, [80, 60], Some(damage));
            assert_eq!(p.upload.rows, 60);
        }
        p.update(6, [80, 70], Some([0, 5, -5]));
        assert_eq!(p.upload.rows, 70);
    }

    #[test]
    fn released_slots_are_retained_and_reused_within_the_two_frame_budget() {
        let mut p = Plan::default();
        // 10x20 RGBA8: two frames is 40 rows or 1600 bytes.
        p.update(1, [10, 20], None);
        assert_eq!(p.upload.slot, 1);
        assert_eq!(p.release, 0);
        p.update(2, [10, 20], Some([18, 2, 2]));
        assert_eq!(p.upload.slot, 28);
        assert_eq!(p.release, 0);
        assert_eq!(p.slot_bytes[28], 10 * 2 * 4);
        // A full frame makes slot 28 stale but retains it without a clear.
        p.update(3, [10, 20], None);
        assert_eq!(p.upload.slot, 1);
        assert_eq!(p.release, 0);
        assert_eq!(p.slot_bytes[28], 10 * 2 * 4);
        // The next patch reuses the stale allocated slot instead of growing.
        p.update(4, [10, 20], Some([18, 2, 2]));
        assert_eq!(p.upload.slot, 28);
        assert_eq!(p.release, 0);
        let total: usize = p.slot_bytes.iter().sum();
        assert_eq!(total, 10 * 20 * 4 + 10 * 2 * 4);
        assert!(total <= 10 * 20 * 4 * TEXTURE_FRAMES);
    }

    #[test]
    fn patch_prefers_a_stale_slot_with_matching_dimensions() {
        let mut p = Plan::default();
        p.update(1, [10, 20], None);
        // Two live patch textures of different heights: 10x2 in slot 28 and
        // 10x4 in slot 29.
        p.update(2, [10, 20], Some([18, 2, 2]));
        assert_eq!(p.upload.slot, 28);
        p.update(3, [10, 20], Some([0, 4, 0]));
        assert_eq!(p.upload.slot, 29);
        assert_eq!(p.slot_bytes[28], 10 * 2 * 4);
        assert_eq!(p.slot_bytes[29], 10 * 4 * 4);
        // A full frame makes both patch slots stale and retains them.
        p.update(4, [10, 20], None);
        assert_eq!(p.release, 0);
        assert_eq!(p.slot_dims[28], (10, 2));
        assert_eq!(p.slot_dims[29], (10, 4));
        // A 10x2 patch reuses the matching smaller slot instead of the
        // larger 10x4 slot so the backend can overwrite it without realloc.
        p.update(5, [10, 20], Some([18, 2, 2]));
        assert_eq!(p.upload.slot, 28);
        assert_eq!(p.upload.rows, 2);
        assert_eq!(p.release, 0);
        assert_eq!(
            p.slot_bytes.iter().sum::<usize>(),
            10 * 20 * 4 + 10 * 2 * 4 + 10 * 4 * 4
        );
        // After a width change neither stale slot matches; the larger stale
        // slot is reused and its accounted bytes shrink to the new texture.
        p.update(6, [12, 20], None);
        assert_eq!(p.release, 0);
        p.update(7, [12, 20], Some([18, 2, 2]));
        assert_eq!(p.upload.slot, 29);
        assert_eq!(p.slot_dims[29], (12, 2));
        assert_eq!(p.release, 0);
        let total: usize = p.slot_bytes.iter().sum();
        assert_eq!(total, 12 * 20 * 4 + 10 * 2 * 4 + 12 * 2 * 4);
        assert!(total <= 12 * 20 * 4 * TEXTURE_FRAMES);
        // Shrinking the frame releases stale textures and clears their
        // dimensions along with their accounted bytes.
        p.update(8, [4, 2], None);
        assert_eq!(p.release, (1u64 << 28) | (1u64 << 29));
        assert_eq!(p.slot_bytes[28], 0);
        assert_eq!(p.slot_bytes[29], 0);
        assert_eq!(p.slot_dims[28], (0, 0));
        assert_eq!(p.slot_dims[29], (0, 0));
        assert_eq!(p.slot_bytes.iter().sum::<usize>(), 4 * 2 * 4);
    }

    #[test]
    fn retained_slots_evict_explicitly_when_the_budget_shrinks() {
        let mut p = Plan::default();
        p.update(1, [10, 20], None);
        p.update(2, [10, 20], Some([18, 2, 2]));
        p.update(3, [10, 20], None);
        // Slot 28 is stale and retained (80 bytes) after the full frame.
        assert_eq!(p.release, 0);
        assert_eq!(p.slot_bytes[28], 80);
        // Shrinking to 4x2 gives a 64-byte two-frame budget. Slot 1 is
        // overwritten with 32 bytes, so slot 28 must be explicitly cleared.
        p.update(4, [4, 2], None);
        assert_eq!(p.upload.slot, 1);
        assert_eq!(p.upload.rows, 2);
        assert_eq!(p.slot_bytes[1], 4 * 2 * 4);
        assert_eq!(p.slot_bytes[28], 0);
        assert_eq!(p.release, 1u64 << 28);
        let total: usize = p.slot_bytes.iter().sum();
        assert_eq!(total, 32);
        assert!(total <= 4 * 2 * 4 * TEXTURE_FRAMES);
    }

    #[test]
    fn invalidation_keeps_retained_slot_accounting_and_release_masks() {
        let mut p = Plan::default();
        assert_eq!(p.slot_bytes, [0; 64]);
        p.update(1, [10, 20], None);
        p.update(2, [10, 20], Some([18, 2, 2]));
        p.update(3, [10, 20], None);
        assert_eq!(p.slot_bytes[28], 80);
        // Tab switches call invalidate while the physical slot stays allocated.
        p.invalidate();
        assert_eq!(p.slot_bytes[28], 80);
        p.update(4, [10, 20], None);
        assert_eq!(p.slot_bytes[28], 80);
        assert_eq!(p.release, 0);
        // Shrinking the frame requires explicit cleanup of the stale slot.
        p.update(5, [4, 2], None);
        assert_eq!(p.release, 1u64 << 28);
        // Acknowledging the upload and invalidating before the UI consumes the
        // mask must not discard the pending cleanup.
        p.uploaded();
        assert_eq!(p.release, 1u64 << 28);
        p.invalidate();
        assert_eq!(p.release, 1u64 << 28);
        assert_eq!(p.slot_bytes[28], 0);
    }

    #[test]
    fn adjacent_bands_merge_across_stationary_and_moving_layers() {
        let scroll = Scroll {
            top_rows: TOP,
            bottom_rows: BOTTOM,
        };
        let mut m = Model::new();
        let base = expected_frame(0);
        m.frame(1, 1, &base, None, scroll);
        assert_eq!(m.plan.bands.len(), 1);
        assert_eq!(m.plan.bands[0].y, 0);
        assert_eq!(m.plan.bands[0].rows, H);
        assert_eq!(m.plan.bands[0].source, 0);
        assert_eq!(m.rendered(), base);
    }

    #[test]
    fn preview_rejects_overlapping_slices_and_invalid_texture_offsets() {
        let mut p = Plan::default();
        p.size = [10, H];
        p.frame = 1;
        p.frame_id = 1;
        p.scroll = Scroll::default();
        let overscan = Slice {
            slot: 1,
            y: -1,
            source: 0,
            rows: H + 2,
            height: H + 2,
            fixed: false,
        };
        p.slices = vec![
            overscan,
            Slice {
                slot: 28,
                ..overscan
            },
        ];
        // Both translated slices cover the complete viewport.
        assert!(!p.preview(1, 1, 0, 0));
        p.slices = vec![Slice {
            slot: 1,
            y: 0,
            source: H - 2,
            rows: 4,
            height: H,
            fixed: false,
        }];
        // source + rows exceeds the texture height.
        assert!(!p.preview(1, 1, 0, 0));
    }

    const H: usize = 60;
    const TOP: usize = 4;
    const BOTTOM: usize = 6;

    fn expected_frame(scroll: i64) -> Vec<i64> {
        let mut rows = Vec::with_capacity(H);
        for y in 0..H {
            rows.push(if y < TOP {
                100_000 + y as i64
            } else if y >= H - BOTTOM {
                200_000 + y as i64
            } else {
                10_000 + scroll + (y - TOP) as i64
            });
        }
        rows
    }

    fn plain_frame(scroll: i64) -> Vec<i64> {
        (0..H).map(|y| 10_000 + scroll + y as i64).collect()
    }

    /// Apply an authoritative frame the way the engine does: the shared
    /// mapping is the complete frame, and only the declared strip crosses to
    /// the UI. The model also simulates an engine that sends the whole frame
    /// on a fallback (upload rows == height).
    struct Model {
        plan: Plan,
        textures: Vec<Vec<i64>>,
    }

    impl Model {
        fn new() -> Self {
            Self {
                plan: Plan::default(),
                textures: vec![vec![]; 64],
            }
        }

        fn frame(
            &mut self,
            frame: u64,
            frame_id: u64,
            image: &[i64],
            damage: Option<[i64; 3]>,
            scroll: Scroll,
        ) {
            self.plan
                .update_certified(frame, frame_id, [10, image.len()], damage, scroll);
            for (slot, tex) in self.textures.iter_mut().enumerate() {
                if self.plan.release & (1u64 << slot) != 0 {
                    tex.clear();
                }
            }
            let u = self.plan.upload;
            if u.rows > 0 {
                self.textures[u.slot as usize] = image[u.y..u.y + u.rows].to_vec();
            }
        }

        fn rendered(&self) -> Vec<i64> {
            self.rendered_bands(&self.plan.bands)
        }

        fn rendered_bands(&self, bands: &[Band]) -> Vec<i64> {
            let mut out = Vec::new();
            for b in bands {
                assert_eq!(b.y, out.len());
                let tex = &self.textures[b.slot as usize];
                assert_eq!(tex.len(), b.height, "texture height");
                assert!(b.source + b.rows <= tex.len());
                out.extend_from_slice(&tex[b.source..b.source + b.rows]);
            }
            out
        }

        fn assert_limits(&self) {
            let [w, h] = self.plan.size;
            assert!(!self.plan.bands.is_empty());
            assert!(self.plan.bands.len() <= MAX_BANDS);
            assert!(self.plan.slices.len() <= MAX_SLICES);
            assert!(resident_rows(&self.plan.slices) <= h * TEXTURE_FRAMES);
            let bytes: usize = self.plan.slot_bytes.iter().sum();
            assert!(bytes <= w * h * 4 * TEXTURE_FRAMES);
            let total: usize = self.textures.iter().map(Vec::len).sum();
            assert!(total <= h * TEXTURE_FRAMES);
            assert_eq!(self.plan.release & slots(&self.plan.slices), 0);
            assert_eq!(
                self.plan.release & (1u64 << self.plan.upload.slot),
                0
            );
            assert!(self.plan.upload.rows > 0 && self.plan.upload.rows <= h);
            assert!(self.plan.upload.y + self.plan.upload.rows <= h);
        }
    }

    #[test]
    fn stationary_rows_stay_put_while_the_middle_scrolls() {
        let scroll = Scroll {
            top_rows: TOP,
            bottom_rows: BOTTOM,
        };
        let mut m = Model::new();
        let base = expected_frame(0);
        m.frame(1, 1, &base, None, scroll);
        assert_eq!(m.rendered(), base);
        // Scroll down 8 rows: the exposed strip is the bottom of the middle.
        let next = expected_frame(8);
        m.frame(2, 2, &next, Some([46, 8, 8]), scroll);
        assert_eq!(m.plan.upload.y, 46);
        assert_eq!(m.plan.upload.rows, 8);
        assert_eq!(m.rendered(), next);
        // Rows 0..TOP and H-BOTTOM..H are stationary.
        assert_eq!(&m.rendered()[..TOP], &base[..TOP]);
        assert_eq!(&m.rendered()[H - BOTTOM..], &base[H - BOTTOM..]);
        // Scroll up 5 rows: the exposed strip is the top of the middle.
        let back = expected_frame(3);
        m.frame(3, 3, &back, Some([TOP as i64, 5, -5]), scroll);
        assert_eq!(m.plan.upload.y, TOP);
        assert_eq!(m.plan.upload.rows, 5);
        assert_eq!(m.rendered(), back);
        // Stationary rows can change in place with shift 0.
        let mut edited = back.clone();
        edited[1] = 777;
        m.frame(4, 4, &edited, Some([1, 1, 0]), scroll);
        assert_eq!(m.rendered(), edited);
    }

    #[test]
    fn invalid_certified_metadata_falls_back_to_full_frame() {
        let scroll = Scroll {
            top_rows: TOP,
            bottom_rows: BOTTOM,
        };
        let base = expected_frame(0);
        // Stationary rows that do not match the base, a strip outside the
        // moving region, and an oversized shift all require a full read.
        for (next_scroll, damage) in [
            (
                Scroll {
                    top_rows: 5,
                    bottom_rows: BOTTOM,
                },
                [46, 8, 8],
            ),
            (scroll, [0, 4, 4]),
            (scroll, [46, 8, 20]),
            (scroll, [47, 8, 8]),
            (scroll, [46, 7, 8]),
            (Scroll { top_rows: 40, bottom_rows: 30 }, [0, 10, 10]),
        ] {
            let mut m = Model::new();
            m.frame(1, 1, &base, None, scroll);
            let next = expected_frame(8);
            m.frame(2, 2, &next, Some(damage), next_scroll);
            assert_eq!(m.plan.upload.rows, H, "full fallback for {damage:?}");
            assert_eq!(m.rendered(), next);
        }
    }

    #[test]
    fn preview_reuses_retained_bands_for_reverse_scroll() {
        let mut m = Model::new();
        let f0 = plain_frame(0);
        m.frame(1, 1, &f0, None, Scroll::default());
        // No overscan below yet, so a downward preview is refused.
        assert!(!m.plan.preview(1, 8, 0, 0));
        assert_eq!(m.rendered(), f0);
        // Scroll down 8: authoritative frame, strip uploaded.
        let f8 = plain_frame(8);
        m.frame(2, 2, &f8, Some([52, 8, 8]), Scroll::default());
        m.plan.uploaded();
        assert_eq!(m.rendered(), f8);
        // Scroll up 8: all target rows are retained in the original texture.
        assert!(m.plan.preview(2, -8, 0, 0));
        assert!(m.plan.previewing());
        assert_eq!(m.rendered(), f0);
        assert_eq!(m.plan.upload_pending(), false);
        assert_eq!(m.plan.release, 0);
        // Previews are relative to the authoritative base, not the preview.
        assert!(m.plan.preview(2, -4, 0, 0));
        assert_eq!(m.rendered(), plain_frame(4));
        // A stale base id is rejected and withdraws the preview.
        assert!(!m.plan.preview(1, -4, 0, 0));
        assert!(!m.plan.previewing());
        assert_eq!(m.rendered(), f8);
    }

    #[test]
    fn preview_reconciles_when_the_next_frame_differs() {
        let mut m = Model::new();
        let f0 = plain_frame(0);
        m.frame(1, 1, &f0, None, Scroll::default());
        let f8 = plain_frame(8);
        m.frame(2, 2, &f8, Some([52, 8, 8]), Scroll::default());
        m.plan.uploaded();
        assert!(m.plan.preview(2, -8, 0, 0));
        assert_eq!(m.rendered(), f0);
        // The page handled preventDefault or hit a scroll limit and the
        // authoritative frame stays at 8, then scrolls to 3.
        let f3 = plain_frame(3);
        m.frame(3, 3, &f3, Some([0, 5, -5]), Scroll::default());
        assert!(!m.plan.previewing());
        assert!(m.plan.upload_pending());
        assert_eq!(m.rendered(), f3);
    }

    #[test]
    fn preview_never_reads_stationary_overlay_rows_as_moving_content() {
        let scroll = Scroll {
            top_rows: TOP,
            bottom_rows: BOTTOM,
        };
        let mut m = Model::new();
        let f0 = expected_frame(0);
        m.frame(1, 1, &f0, None, scroll);
        let f8 = expected_frame(8);
        m.frame(2, 2, &f8, Some([46, 8, 8]), scroll);
        m.plan.uploaded();
        // Scrolling up 4 needs rows hidden under the top overlay in the base:
        // they were scrolled underneath it by the down scroll and are valid.
        assert!(m.plan.preview(2, -4, TOP, BOTTOM));
        assert_eq!(m.rendered(), expected_frame(4));
        // Up 8 is still fully covered by the moving layer retained under the
        // overlay and above the viewport.
        assert!(m.plan.preview(2, -8, TOP, BOTTOM));
        assert_eq!(m.rendered(), expected_frame(0));
        // Up 12 needs content that was never visible; refuse rather than read
        // the stationary overlay rows as page content.
        assert!(!m.plan.preview(2, -12, TOP, BOTTOM));
        assert_eq!(m.rendered(), f8);
    }

    #[test]
    fn preview_tracks_overscan_across_several_scrolls() {
        let mut m = Model::new();
        m.frame(1, 1, &plain_frame(0), None, Scroll::default());
        m.frame(2, 2, &plain_frame(8), Some([52, 8, 8]), Scroll::default());
        m.frame(3, 3, &plain_frame(16), Some([52, 8, 8]), Scroll::default());
        m.plan.uploaded();
        // Up 5 from 16 shows rows from the original and both strip textures.
        assert!(m.plan.preview(3, -5, 0, 0));
        assert_eq!(m.rendered(), plain_frame(11));
        // Up 16 returns to the first frame, still fully resident.
        assert!(m.plan.preview(3, -16, 0, 0));
        assert_eq!(m.rendered(), plain_frame(0));
        // Up 17 reaches a row that was never retained: refused, base restored.
        assert!(!m.plan.preview(3, -17, 0, 0));
        assert_eq!(m.rendered(), plain_frame(16));
    }

    #[test]
    fn preview_waits_for_upload_and_rejects_bad_geometry() {
        let mut m = Model::new();
        let f0 = plain_frame(0);
        m.frame(1, 1, &f0, None, Scroll::default());
        // The first authoritative frame has not been read from shared memory.
        assert!(!m.plan.preview(1, 1, 0, 0));
        m.plan.uploaded();
        // Zero motion, invalid stationary rows and oversized motion are refused.
        assert!(!m.plan.preview(1, 0, 0, 0));
        assert!(!m.plan.preview(1, 1, 0, H));
        assert!(!m.plan.preview(1, i64::MIN, 0, 0));
        assert!(!m.plan.preview(1, H as i64 + 1, 0, 0));
        // A frame id of zero never matches.
        assert!(!m.plan.preview(0, 1, 0, 0));
        assert_eq!(m.rendered(), f0);
    }

    #[test]
    fn preview_does_not_cross_window_resize_or_invalidation() {
        let mut m = Model::new();
        m.frame(1, 1, &plain_frame(0), None, Scroll::default());
        m.frame(2, 2, &plain_frame(8), Some([52, 8, 8]), Scroll::default());
        m.plan.uploaded();
        // A resize updates the texture size; the old base id cannot preview.
        let resized: Vec<i64> = (0..40).map(|i| 5_000 + i).collect();
        m.frame(3, 3, &resized, None, Scroll::default());
        m.plan.uploaded();
        assert!(!m.plan.preview(2, -8, 0, 0));
        assert_eq!(m.rendered(), resized);
        // Invalidation withdraws a live preview and forces the next frame full.
        m.frame(4, 4, &plain_frame(0), None, Scroll::default());
        m.frame(5, 5, &plain_frame(8), Some([52, 8, 8]), Scroll::default());
        m.plan.uploaded();
        assert!(!m.plan.preview(4, -8, 0, 0));
        assert!(m.plan.preview(5, -8, 0, 0));
        m.plan.invalidate();
        assert!(!m.plan.previewing());
        assert_eq!(m.plan.bands, m.plan.base);
        m.frame(6, 6, &plain_frame(16), Some([52, 8, 8]), Scroll::default());
        assert_eq!(m.plan.upload.rows, H);
        assert_eq!(m.rendered(), plain_frame(16));
    }

    #[test]
    fn single_band_export_is_split_so_uv_metadata_is_honored() {
        // The Blood UI draw path skips UV metadata when only one page image is
        // submitted. Any lone non-full band must be split into two adjacent
        // bands so the metadata is applied.
        let slices = [Slice {
            slot: 1,
            y: 0,
            source: 5,
            rows: H,
            height: H + 10,
            fixed: false,
        }];
        let bands = export_bands(&slices, Scroll::default(), H).unwrap();
        assert_eq!(bands.len(), 2);
        assert_eq!(bands[0].y, 0);
        assert_eq!(bands[0].source, 5);
        assert_eq!(bands[0].rows + bands[1].rows, H);
        assert_eq!(bands[1].source, 5 + bands[0].rows);
        let full = [Slice {
            slot: 1,
            y: 0,
            source: 0,
            rows: H,
            height: H,
            fixed: false,
        }];
        assert_eq!(export_bands(&full, Scroll::default(), H).unwrap().len(), 1);
    }

    #[test]
    fn band_pack_round_trips_all_fields() {
        let b = Band {
            slot: 59,
            y: 4000,
            rows: 4096,
            source: 1234,
            height: 4096,
        };
        let p = b.pack();
        assert_eq!(p & 63, 59);
        assert_eq!((p >> 6) & 8191, 4000);
        assert_eq!((p >> 19) & 8191, 4096);
        assert_eq!((p >> 32) & 8191, 1234);
        assert_eq!((p >> 45) & 8191, 4096);
    }

    #[test]
    fn can_preview_matches_preview_without_mutating() {
        let mut m = Model::new();
        let f0 = plain_frame(0);
        m.frame(1, 1, &f0, None, Scroll::default());
        m.plan.uploaded();
        assert!(!m.plan.can_preview(1, 8, 0, 0));
        assert!(!m.plan.can_preview(1, -8, 0, 0));
        let f8 = plain_frame(8);
        m.frame(2, 2, &f8, Some([52, 8, 8]), Scroll::default());
        m.plan.uploaded();
        let bands = m.plan.bands.clone();
        let revision = m.plan.revision;
        assert!(m.plan.can_preview(2, -8, 0, 0));
        assert_eq!(m.plan.bands, bands);
        assert_eq!(m.plan.revision, revision);
        assert!(!m.plan.previewing());
        assert!(!m.plan.can_preview(2, -9, 0, 0));
        assert!(!m.plan.can_preview(2, -8, 1, 0));
        assert!(!m.plan.can_preview(1, -8, 0, 0));
        assert!(!m.plan.can_preview(2, 0, 0, 0));
        assert!(m.plan.preview(2, -8, 0, 0));
        assert_eq!(m.rendered(), f0);
        assert!(!m.plan.can_preview(2, -9, 0, 0));
    }

    #[test]
    fn authoritative_reverse_scroll_still_uses_the_fresh_upload_strip() {
        let mut m = Model::new();
        m.frame(1, 1, &plain_frame(0), None, Scroll::default());
        m.plan.uploaded();
        m.frame(2, 2, &plain_frame(8), Some([52, 8, 8]), Scroll::default());
        m.plan.uploaded();
        // Rows 0..5 happen to still be resident in the original texture, but
        // the authoritative frame may repaint them. Without pixel-level byte
        // certainty the compositor must read the uploaded strip, never reuse
        // the older texture rows.
        let mut image = plain_frame(3);
        for row in 0..5 {
            image[row] = 777_000 + row as i64;
        }
        m.frame(3, 3, &image, Some([0, 5, -5]), Scroll::default());
        assert_eq!(m.plan.upload.y, 0);
        assert_eq!(m.plan.upload.rows, 5);
        assert!(m.plan.upload_pending());
        assert_eq!(m.rendered(), image);
    }

    #[test]
    fn long_forward_and_reverse_scrolls_keep_a_rolling_overscan_window() {
        let mut m = Model::new();
        let step = 8i64;
        let mut scroll = 0i64;
        let mut frame = 1u64;
        m.frame(1, 1, &plain_frame(0), None, Scroll::default());
        m.plan.uploaded();
        for _ in 0..24 {
            let next = scroll + step;
            frame += 1;
            m.frame(
                frame,
                frame,
                &plain_frame(next),
                Some([H as i64 - step, step, step]),
                Scroll::default(),
            );
            m.plan.uploaded();
            scroll = next;
            assert_eq!(m.plan.upload.rows, step as usize, "forward frame {frame}");
            assert_eq!(m.rendered(), plain_frame(scroll), "forward pixels {frame}");
            assert!(m.plan.bands.len() <= MAX_BANDS);
            let total: usize = m.textures.iter().map(Vec::len).sum();
            assert!(total <= H * TEXTURE_FRAMES, "two-frame cap: {total}");
        }
        // Rolling history above the viewport allows a reverse preview of 40
        // rows without any new upload.
        assert!(m.plan.can_preview(frame, -40, 0, 0));
        assert!(m.plan.preview(frame, -40, 0, 0));
        assert_eq!(m.rendered(), plain_frame(scroll - 40));
        // Authoritative reverse scrolls keep rolling the window instead of
        // rebuilding the full frame.
        for _ in 0..24 {
            let next = scroll - step;
            frame += 1;
            m.frame(
                frame,
                frame,
                &plain_frame(next),
                Some([0, step, -step]),
                Scroll::default(),
            );
            m.plan.uploaded();
            scroll = next;
            assert_eq!(m.plan.upload.rows, step as usize, "reverse frame {frame}");
            assert_eq!(m.rendered(), plain_frame(scroll), "reverse pixels {frame}");
            assert!(m.plan.bands.len() <= MAX_BANDS);
            let total: usize = m.textures.iter().map(Vec::len).sum();
            assert!(total <= H * TEXTURE_FRAMES, "two-frame cap: {total}");
        }
        assert_eq!(scroll, 0);
        assert_eq!(m.rendered(), plain_frame(0));
        // Reversing rolled overscan to the other side of the viewport too.
        assert!(m.plan.can_preview(frame, 40, 0, 0));
        assert!(m.plan.preview(frame, 40, 0, 0));
        assert_eq!(m.rendered(), plain_frame(40));
    }

    #[test]
    fn many_one_row_scrolls_compact_bands_instead_of_rebuilding() {
        let mut m = Model::new();
        m.frame(1, 1, &plain_frame(0), None, Scroll::default());
        m.plan.uploaded();
        let mut frame = 1u64;
        let mut max_upload = 1usize;
        for step in 1..=160u64 {
            frame += 1;
            let scroll = step as i64;
            m.frame(
                frame,
                frame,
                &plain_frame(scroll),
                Some([H as i64 - 1, 1, 1]),
                Scroll::default(),
            );
            m.plan.uploaded();
            max_upload = max_upload.max(m.plan.upload.rows);
            assert!(
                m.plan.upload.rows > 0 && m.plan.upload.rows < H,
                "partial upload at step {step}: {}",
                m.plan.upload.rows
            );
            assert!(
                m.plan.bands.len() <= MAX_BANDS,
                "band cap at step {step}: {}",
                m.plan.bands.len()
            );
            assert_eq!(m.rendered(), plain_frame(scroll), "pixels at step {step}");
            let total: usize = m.textures.iter().map(Vec::len).sum();
            assert!(total <= H * TEXTURE_FRAMES, "two-frame cap: {total}");
            assert!(m.plan.slices.len() <= MAX_SLICES);
        }
        assert!(max_upload > 1, "compaction should coalesce bands");
    }

    #[test]
    fn stationary_bands_survive_long_forward_and_reverse_scrolling() {
        let scroll = Scroll {
            top_rows: TOP,
            bottom_rows: BOTTOM,
        };
        let base = expected_frame(0);
        let mut m = Model::new();
        m.frame(1, 1, &base, None, scroll);
        m.plan.uploaded();
        let mut frame = 1u64;
        let mut y = 0i64;
        for _ in 0..24 {
            frame += 1;
            y += 8;
            m.frame(frame, frame, &expected_frame(y), Some([46, 8, 8]), scroll);
            m.plan.uploaded();
            let rendered = m.rendered();
            assert_eq!(rendered, expected_frame(y));
            assert_eq!(&rendered[..TOP], &base[..TOP]);
            assert_eq!(&rendered[H - BOTTOM..], &base[H - BOTTOM..]);
            assert!(m.plan.upload.rows < H);
            assert!(m.plan.bands.len() <= MAX_BANDS);
            let total: usize = m.textures.iter().map(Vec::len).sum();
            assert!(total <= H * TEXTURE_FRAMES, "two-frame cap: {total}");
        }
        for _ in 0..24 {
            frame += 1;
            y -= 8;
            m.frame(
                frame,
                frame,
                &expected_frame(y),
                Some([TOP as i64, 8, -8]),
                scroll,
            );
            m.plan.uploaded();
            let rendered = m.rendered();
            assert_eq!(rendered, expected_frame(y));
            assert_eq!(&rendered[..TOP], &base[..TOP]);
            assert_eq!(&rendered[H - BOTTOM..], &base[H - BOTTOM..]);
            assert!(m.plan.upload.rows < H);
            assert!(m.plan.bands.len() <= MAX_BANDS);
            let total: usize = m.textures.iter().map(Vec::len).sum();
            assert!(total <= H * TEXTURE_FRAMES, "two-frame cap: {total}");
        }
        assert_eq!(y, 0);
        assert_eq!(m.rendered(), base);
    }

    #[test]
    fn worst_case_mixed_scrolls_keep_pixels_and_limits() {
        let h = H;
        let top = TOP;
        let bottom = BOTTOM;
        let moving = h - top - bottom;
        let moving_hi = h - bottom;
        let mut page: Vec<i64> = (0..800).map(|i| 10_000 + i as i64).collect();
        let frame_image = |page: &[i64], scroll: usize| -> Vec<i64> {
            (0..h)
                .map(|y| {
                    if y < top {
                        100_000 + y as i64
                    } else if y >= moving_hi {
                        200_000 + y as i64
                    } else {
                        page[scroll + (y - top)]
                    }
                })
                .collect()
        };
        let scroll_meta = Scroll {
            top_rows: top,
            bottom_rows: bottom,
        };
        let mut m = Model::new();
        let mut scroll = 0usize;
        let mut frame = 1u64;
        let base = frame_image(&page, scroll);
        m.frame(1, 1, &base, None, scroll_meta);
        m.plan.uploaded();
        m.assert_limits();
        let pattern = [
            8i64, -3, 12, -8, 1, -1, 5, -5, 0, 20, -12, 2, -2, 7, -7, 0,
        ];
        for turn in 0..240usize {
            let mut delta = pattern[turn % pattern.len()];
            if delta == 0 {
                // A stationary-eligible frame may still repaint one moving row.
                frame += 1;
                let y = top + ((turn * 7) % moving);
                let page_row = scroll + (y - top);
                page[page_row] = 500_000 + frame as i64;
                let image = frame_image(&page, scroll);
                m.frame(frame, frame, &image, Some([y as i64, 1, 0]), scroll_meta);
                m.plan.uploaded();
                assert_eq!(m.rendered(), image, "edit pixels at turn {turn}");
                m.assert_limits();
            } else {
                let max_scroll = page.len() - h;
                let target = scroll as i64 + delta;
                if !(0..=max_scroll as i64).contains(&target) {
                    delta = -delta;
                }
                let target = scroll as i64 + delta;
                if !(0..=max_scroll as i64).contains(&target) {
                    continue;
                }
                let next = target as usize;
                frame += 1;
                let (first, count) = if delta > 0 {
                    (moving_hi as i64 - delta, delta)
                } else {
                    (top as i64, -delta)
                };
                let image = frame_image(&page, next);
                m.frame(
                    frame,
                    frame,
                    &image,
                    Some([first, count, delta]),
                    scroll_meta,
                );
                m.plan.uploaded();
                scroll = next;
                assert_eq!(m.rendered(), image, "scroll pixels at turn {turn}");
                m.assert_limits();
            }

            if turn % 11 == 3 {
                let max_scroll = (page.len() - h) as i64;
                for offset in [-20i64, -8, -4, -1, 1, 4, 8, 20] {
                    let target = scroll as i64 + offset;
                    if !(0..=max_scroll).contains(&target) {
                        continue;
                    }
                    if m.plan.can_preview(frame, offset, top, bottom) {
                        assert!(m.plan.preview(frame, offset, top, bottom));
                        let expected = frame_image(&page, target as usize);
                        assert_eq!(
                            m.rendered(),
                            expected,
                            "preview {offset} pixels at turn {turn}"
                        );
                        m.plan.cancel_preview();
                    } else {
                        assert!(!m.plan.preview(frame, offset, top, bottom));
                    }
                }
            }
            if turn % 80 == 79 {
                m.plan.invalidate();
            }
        }
    }

    #[test]
    fn max_dimension_rows_fit_pack_and_budget() {
        let h = 4096usize;
        let frame_image = |scroll: i64| -> Vec<i64> {
            (0..h).map(|y| 1_000_000 + scroll + y as i64).collect()
        };
        let mut m = Model::new();
        let f0 = frame_image(0);
        m.frame(1, 1, &f0, None, Scroll::default());
        m.plan.uploaded();
        m.assert_limits();
        let f8 = frame_image(8);
        m.frame(
            2,
            2,
            &f8,
            Some([h as i64 - 8, 8, 8]),
            Scroll::default(),
        );
        m.plan.uploaded();
        m.assert_limits();
        assert_eq!(m.rendered(), f8);
        assert!(m.plan.can_preview(2, -8, 0, 0));
        assert!(m.plan.preview(2, -8, 0, 0));
        assert_eq!(m.rendered(), f0);
        for b in &m.plan.bands {
            assert!(b.y < 8192 && b.rows <= 4096);
            assert!(b.source < 8192 && b.height <= 4096);
        }
        let f4 = frame_image(4);
        m.frame(3, 3, &f4, Some([0, 4, -4]), Scroll::default());
        m.plan.uploaded();
        m.assert_limits();
        assert_eq!(m.rendered(), f4);
    }
}
