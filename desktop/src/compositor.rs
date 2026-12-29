//! Track which rows of the page are resident in each Blood UI texture.
//! The GPU samples these disjoint slices in a single frame, without having
//! to download or re-upload the parts that moved.

// 1 is the original page, 2..27 are Chromium icons. Keep the number of
// draws and total retained texture bytes bounded, even for one-pixel edits.
const PATCHES: std::ops::Range<u32> = 28..60;

#[derive(Clone, Copy, Debug, Default)]
pub struct Band {
    pub slot: u32,
    pub y: usize,
    pub rows: usize,
    source: usize,
    height: usize,
}

impl Band {
    // Four 13-bit values (0..4096) and a 6-bit external slot.
    pub fn pack(self) -> u64 {
        self.slot as u64
            | (self.y as u64) << 6
            | (self.rows as u64) << 19
            | (self.source as u64) << 32
            | (self.height as u64) << 45
    }
}

#[derive(Default)]
pub struct Plan {
    pub bands: Vec<Band>,
    pub upload: Band,
    pub release: u64,
    size: [usize; 2],
    frame: u64,
}

fn slots(bands: &[Band]) -> u64 {
    bands.iter().fold(0, |mask, b| mask | (1 << b.slot))
}

impl Plan {
    pub fn update(&mut self, frame: u64, size: [usize; 2], damage: Option<[i64; 3]>) {
        if self.frame == frame {
            return;
        }
        let old = slots(&self.bands);
        let partial = self.size == size
            && self.frame.checked_add(1) == Some(frame)
            && damage.is_some_and(|d| self.patch(d));
        if !partial {
            self.upload = Band {
                slot: 1,
                rows: size[1],
                height: size[1],
                ..Band::default()
            };
            self.bands.clear();
            self.bands.push(self.upload);
        }
        self.release = old & !slots(&self.bands);
        self.size = size;
        self.frame = frame;
    }

    fn patch(&mut self, [first, count, shift]: [i64; 3]) -> bool {
        let h = self.size[1] as i64;
        if !(0..h).contains(&first)
            || !(1..=h - first).contains(&count)
            || count * 4 >= h * 3
            || (shift != 0
                && !((shift == count && first + count == h) || (shift == -count && first == 0)))
        {
            return false;
        }
        // Move old bands in device pixels, cropping at the viewport and
        // splitting around the newly painted interval. Preserve UV offsets.
        let mut next = Vec::with_capacity(self.bands.len() + 2);
        let mut used = 0u64;
        let mut resident = count;
        for b in &self.bands {
            let top = b.y as i64 - shift;
            let bottom = top + b.rows as i64;
            for (lo, hi) in [(0, first), (first + count, h)] {
                let y = top.max(lo);
                let end = bottom.min(hi);
                if end <= y {
                    continue;
                }
                if used & (1 << b.slot) == 0 {
                    used |= 1 << b.slot;
                    resident += b.height as i64;
                }
                next.push(Band {
                    y: y as usize,
                    rows: (end - y) as usize,
                    source: b.source + (y - top) as usize,
                    ..*b
                });
            }
        }
        if next.len() >= 32 || resident > 2 * h {
            return false;
        }
        let Some(slot) = PATCHES.into_iter().find(|s| used & (1u64 << s) == 0) else {
            return false;
        };
        self.upload = Band {
            slot,
            y: first as usize,
            rows: count as usize,
            source: 0,
            height: count as usize,
        };
        let index = next.partition_point(|b| b.y < self.upload.y);
        next.insert(index, self.upload);
        self.bands = next;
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
}
