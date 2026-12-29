//! Track which rows of the page are resident in each Blood UI texture.
//! The GPU samples these disjoint slices in a single frame, without having
//! to download or re-upload the parts that moved.
//!
//! Engine-certified scrolls may designate stationary top/bottom rows
//! (`scrollTopRows`/`scrollBottomRows`). Retained texture rows outside the
//! viewport are kept as overscan so an authoritative `Blood.scrollPreview`
//! can be composited on the GPU before the next frame arrives. Previews never
//! replace authoritative rows: the next `Blood.frame` rebuilds from the
//! authoritative base and always wins.

use crate::surface::Scroll;

// 1 is the original page, 2..27 are Chromium icons. Keep the number of
// draws and total retained texture bytes bounded, even for one-pixel edits.
const PATCHES: std::ops::Range<u32> = 28..60;
const MAX_BANDS: usize = 32;
const MAX_SLICES: usize = 64;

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

    fn contains(self, row: i64) -> bool {
        self.y <= row && row < self.end()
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

/// Build the visible, sorted, gap-free band list the Blood UI draws. Returns
/// `None` when the slices do not cover every visible row exactly once or when
/// they cannot be represented within the UI's draw budget.
fn export_bands(slices: &[Slice], scroll: Scroll, h: usize) -> Option<Vec<Band>> {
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
    let mut cursor = 0usize;
    for b in &bands {
        if b.y != cursor || b.rows == 0 {
            return None;
        }
        cursor += b.rows;
    }
    if cursor != h || bands.len() > MAX_BANDS {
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

#[derive(Default)]
pub struct Plan {
    /// Visible bands to submit to the Blood UI (authoritative or preview).
    pub bands: Vec<Band>,
    /// The texture rows the Blood UI must read from shared memory, if any.
    pub upload: Band,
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
        let old = slots(&self.slices);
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
        self.release = old & !slots(&self.slices);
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
    pub fn invalidate(&mut self) {
        self.invalid = true;
        self.cancel_preview();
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
        if base_frame_id == 0
            || base_frame_id != self.frame_id
            || self.frame == 0
            || self.invalid
            || self.upload_pending
            || scroll_rows == 0
            || top_rows != self.scroll.top_rows
            || bottom_rows != self.scroll.bottom_rows
        {
            self.cancel_preview();
            return false;
        }
        let h = self.size[1];
        if h == 0 || top_rows.saturating_add(bottom_rows) >= h {
            self.cancel_preview();
            return false;
        }
        let moving = h - top_rows - bottom_rows;
        if scroll_rows.unsigned_abs() > moving as u64 {
            self.cancel_preview();
            return false;
        }
        let top = top_rows as i64;
        let bottom = bottom_rows as i64;
        let moving_hi = h as i64 - bottom;
        let mut bands: Vec<Band> = Vec::new();
        let mut run: Option<(usize, usize, u32, usize)> = None;
        for y in 0..h {
            let row = y as i64;
            let fixed = row < top || row >= moving_hi;
            let source_row = if fixed { row } else { row + scroll_rows };
            let Some(slice) = self
                .slices
                .iter()
                .copied()
                .find(|s| s.fixed == fixed && s.contains(source_row))
            else {
                self.cancel_preview();
                return false;
            };
            let texture_row = slice.texture_row(source_row);
            if texture_row >= slice.height {
                self.cancel_preview();
                return false;
            }
            match run {
                Some((source, height, slot, rows))
                    if source + rows == texture_row && height == slice.height && slot == slice.slot =>
                {
                    run = Some((source, height, slot, rows + 1));
                }
                Some((source, height, slot, rows)) => {
                    bands.push(Band {
                        slot,
                        y: y - rows,
                        rows,
                        source,
                        height,
                    });
                    run = Some((texture_row, slice.height, slice.slot, 1));
                }
                None => run = Some((texture_row, slice.height, slice.slot, 1)),
            }
        }
        if let Some((source, height, slot, rows)) = run {
            bands.push(Band {
                slot,
                y: h - rows,
                rows,
                source,
                height,
            });
        }
        if bands.is_empty() || bands.len() > MAX_BANDS {
            self.cancel_preview();
            return false;
        }
        if bands.len() == 1 && !bands[0].is_full_page(h) {
            let b = bands[0];
            if b.rows < 2 {
                self.cancel_preview();
                return false;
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
        self.bands = bands;
        self.previewing = true;
        self.upload_pending = false;
        self.release = 0;
        self.revision = self.revision.wrapping_add(1);
        true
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
        let mut next = Vec::with_capacity(self.slices.len() + 3);
        for s in &self.slices {
            // Stationary rows stay put; moving rows translate, including rows
            // currently retained outside the viewport or under stationary
            // overlays.
            let moved = if s.fixed {
                *s
            } else {
                Slice {
                    y: s.y - shift,
                    ..*s
                }
            };
            clip_out(&mut next, moved, first, first + count);
        }
        let used = slots(&next);
        let Some(slot) = PATCHES.clone().find(|s| used & (1u64 << s) == 0) else {
            return false;
        };
        let upload = Band {
            slot,
            y: first as usize,
            rows: count as usize,
            source: 0,
            height: count as usize,
        };
        // Replace the painted interval in both layers where it overlaps them.
        let mut add_upload = |lo: i64, hi: i64, fixed: bool| {
            let start = first.max(lo);
            let end = (first + count).min(hi);
            if end > start {
                next.push(Slice {
                    slot,
                    y: start,
                    source: (start - first) as usize,
                    rows: (end - start) as usize,
                    height: count as usize,
                    fixed,
                });
            }
        };
        add_upload(0, top, true);
        add_upload(top, moving_hi, false);
        add_upload(moving_hi, h, true);
        let next = merge_slices(next);
        if next.len() > MAX_SLICES
            || resident_rows(&next) > 2 * h as usize
            || !slices_consistent(&next)
            || export_bands(&next, scroll, h as usize).is_none()
        {
            return false;
        }
        self.slices = next;
        self.upload = upload;
        true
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
}
