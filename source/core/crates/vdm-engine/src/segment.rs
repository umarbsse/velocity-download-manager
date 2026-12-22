//! Dynamic segmentation: the live segment table.
//!
//! Each segment `[start, end)` has three cursors:
//! - `pos`: bytes up to here are written to the OS (counted as downloaded);
//! - `reserved`: bytes up to here are received and assigned to the owning
//!   connection's buffer (`pos <= reserved <= end`);
//! - `end`: may shrink when another connection splits the segment.
//!
//! A split never moves `end` below `reserved`, so data a connection has already
//! accepted can always be written. When a connection becomes idle it claims an
//! unowned segment, or else splits the segment with the most unreserved bytes
//! at its midpoint and takes the upper half ("work stealing").

use crate::types::{Segment, UNKNOWN_END};

/// Split points are aligned to this many bytes.
pub const DEFAULT_ALIGN: u64 = 64 * 1024;

#[derive(Debug, Clone)]
struct Live {
    seg: Segment,
    reserved: u64,
    owner: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct SegTable {
    segs: Vec<Live>,
    min_split: u64,
    align: u64,
}

/// A claimed piece of work for a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Claim {
    pub idx: usize,
    /// First byte to request (equals `pos` at claim time).
    pub from: u64,
    /// Current end (exclusive); may shrink later.
    pub end: u64,
}

impl SegTable {
    /// `min_split`: a segment is split only if both halves get at least this many bytes.
    pub fn new(segments: Vec<Segment>, min_split: u64, align: u64) -> Self {
        let segs = segments
            .into_iter()
            .map(|s| Live {
                reserved: s.pos,
                seg: s,
                owner: None,
            })
            .collect();
        SegTable {
            segs,
            min_split: min_split.max(1),
            align: align.max(1),
        }
    }

    pub fn len(&self) -> usize {
        self.segs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.segs.is_empty()
    }

    pub fn segment(&self, idx: usize) -> Segment {
        self.segs[idx].seg
    }

    pub fn owner(&self, idx: usize) -> Option<usize> {
        self.segs[idx].owner
    }

    /// Assign `idx` to `worker` directly (used for the probe connection).
    pub fn assign(&mut self, idx: usize, worker: usize) -> Claim {
        let l = &mut self.segs[idx];
        l.owner = Some(worker);
        l.reserved = l.seg.pos;
        Claim {
            idx,
            from: l.seg.pos,
            end: l.seg.end,
        }
    }

    /// Find work for `worker`: the largest unowned unfinished segment, otherwise
    /// a split of the owned segment with the most unreserved bytes.
    pub fn claim(&mut self, worker: usize) -> Option<Claim> {
        let unowned = self
            .segs
            .iter()
            .enumerate()
            .filter(|(_, l)| l.owner.is_none() && !l.seg.is_done())
            .max_by_key(|(_, l)| l.seg.remaining())
            .map(|(i, _)| i);
        if let Some(idx) = unowned {
            return Some(self.assign(idx, worker));
        }

        let (idx, unreserved) = self
            .segs
            .iter()
            .enumerate()
            .filter(|(_, l)| l.owner.is_some() && l.seg.end != UNKNOWN_END)
            .map(|(i, l)| (i, l.seg.end - l.reserved))
            .max_by_key(|&(_, r)| r)?;
        if unreserved < 2 * self.min_split {
            return None;
        }
        let victim = &self.segs[idx];
        let mut mid = victim.reserved + unreserved / 2;
        mid = mid.div_ceil(self.align) * self.align;
        let end = victim.seg.end;
        if mid <= victim.reserved || mid >= end || end - mid < self.min_split {
            return None;
        }
        self.segs[idx].seg.end = mid;
        self.segs.push(Live {
            seg: Segment {
                start: mid,
                end,
                pos: mid,
            },
            reserved: mid,
            owner: Some(worker),
        });
        Some(Claim {
            idx: self.segs.len() - 1,
            from: mid,
            end,
        })
    }

    /// Reserve up to `want` bytes for segment `idx`. Returns `(offset, granted)`;
    /// `granted < want` means the segment end was reached.
    pub fn reserve(&mut self, idx: usize, want: u64) -> (u64, u64) {
        let l = &mut self.segs[idx];
        let granted = want.min(l.seg.end.saturating_sub(l.reserved));
        let off = l.reserved;
        l.reserved += granted;
        (off, granted)
    }

    /// Mark bytes up to `upto` as written to the OS.
    pub fn commit(&mut self, idx: usize, upto: u64) {
        let l = &mut self.segs[idx];
        debug_assert!(upto <= l.reserved && upto >= l.seg.pos);
        l.seg.pos = upto.min(l.reserved).max(l.seg.pos);
    }

    /// Give the segment back (connection failed or stopped). Unwritten
    /// reservations are discarded.
    pub fn release(&mut self, idx: usize) {
        let l = &mut self.segs[idx];
        l.owner = None;
        l.reserved = l.seg.pos;
    }

    /// For unknown-length downloads: the stream ended, so the segment is done.
    pub fn finish_unknown(&mut self, idx: usize) -> u64 {
        let l = &mut self.segs[idx];
        l.seg.end = l.seg.pos;
        l.reserved = l.seg.pos;
        l.seg.pos
    }

    /// Reset a non-resumable segment to its start (data must be re-downloaded).
    pub fn rewind(&mut self, idx: usize) {
        let l = &mut self.segs[idx];
        l.seg.pos = l.seg.start;
        l.reserved = l.seg.start;
    }

    pub fn current_end(&self, idx: usize) -> u64 {
        self.segs[idx].seg.end
    }

    pub fn is_done(&self) -> bool {
        self.segs.iter().all(|l| l.seg.is_done())
    }

    pub fn downloaded(&self) -> u64 {
        self.segs.iter().map(|l| l.seg.pos - l.seg.start).sum()
    }

    pub fn active(&self) -> usize {
        self.segs.iter().filter(|l| l.owner.is_some()).count()
    }

    /// Persistable copy: positions are `pos` (written), never `reserved`.
    /// Finished neighbours are merged to keep the table small.
    pub fn snapshot(&self) -> Vec<Segment> {
        let mut v: Vec<Segment> = self.segs.iter().map(|l| l.seg).collect();
        v.sort_by_key(|s| s.start);
        let mut out: Vec<Segment> = Vec::with_capacity(v.len());
        for s in v {
            if let Some(last) = out.last_mut() {
                if last.is_done() && last.end == s.start {
                    *last = Segment {
                        start: last.start,
                        end: s.end,
                        pos: s.pos,
                    };
                    continue;
                }
            }
            out.push(s);
        }
        out
    }

    /// Owned-segment details for progress display: (segment, owned).
    pub fn view(&self) -> Vec<(Segment, bool)> {
        let mut v: Vec<(Segment, bool)> = self
            .segs
            .iter()
            .map(|l| (l.seg, l.owner.is_some()))
            .collect();
        v.sort_by_key(|(s, _)| s.start);
        v
    }
}

/// Check that `segments` exactly tile `[0, total)` with no gaps or overlaps and
/// valid cursors.
pub fn validate_tiling(segments: &[Segment], total: u64) -> Result<(), String> {
    let mut v = segments.to_vec();
    v.sort_by_key(|s| s.start);
    let mut expect = 0u64;
    for s in &v {
        if s.start != expect {
            return Err(format!(
                "gap or overlap at byte {expect} (segment starts at {})",
                s.start
            ));
        }
        if s.end < s.start || s.pos < s.start || s.pos > s.end {
            return Err(format!("invalid segment {s:?}"));
        }
        expect = s.end;
    }
    if expect != total {
        return Err(format!("segments end at {expect}, file size is {total}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1024 * 1024;

    fn table(total: u64) -> SegTable {
        SegTable::new(
            vec![Segment {
                start: 0,
                end: total,
                pos: 0,
            }],
            256 * 1024,
            DEFAULT_ALIGN,
        )
    }

    #[test]
    fn first_claim_takes_whole_unowned_segment() {
        let mut t = table(10 * MB);
        assert_eq!(
            t.claim(0),
            Some(Claim {
                idx: 0,
                from: 0,
                end: 10 * MB
            })
        );
    }

    #[test]
    fn idle_workers_split_largest_remaining_at_aligned_midpoint() {
        let mut t = table(10 * MB);
        t.claim(0).unwrap();
        let c1 = t.claim(1).unwrap();
        assert_eq!(c1.from, 5 * MB);
        assert_eq!(c1.from % DEFAULT_ALIGN, 0);
        assert_eq!(t.current_end(0), 5 * MB);
        let c2 = t.claim(2).unwrap();
        // Both halves have 5 MB; ties pick the later one, so a quarter boundary.
        assert!(
            c2.from == 2 * MB + MB / 2 || c2.from == 7 * MB + MB / 2,
            "{c2:?}"
        );
        validate_tiling(&t.snapshot(), 10 * MB).unwrap();
    }

    #[test]
    fn split_respects_reserved_bytes() {
        let mut t = table(4 * MB);
        t.claim(0).unwrap();
        let (off, g) = t.reserve(0, 3 * MB);
        assert_eq!((off, g), (0, 3 * MB));
        let c = t.claim(1).unwrap();
        assert!(c.from >= 3 * MB, "split must be above reserved: {c:?}");
        assert_eq!(t.current_end(0), c.from);
        // Worker 0 can still reserve up to the new end only.
        let (_, g) = t.reserve(0, 10 * MB);
        assert_eq!(g, c.from - 3 * MB);
        assert_eq!(t.reserve(0, 1).1, 0, "segment end reached");
    }

    #[test]
    fn no_split_below_min_size() {
        let mut t = SegTable::new(
            vec![Segment {
                start: 0,
                end: 400 * 1024,
                pos: 0,
            }],
            256 * 1024,
            DEFAULT_ALIGN,
        );
        t.claim(0).unwrap();
        assert_eq!(t.claim(1), None);
    }

    #[test]
    fn unknown_length_is_never_split() {
        let mut t = SegTable::new(
            vec![Segment {
                start: 0,
                end: UNKNOWN_END,
                pos: 0,
            }],
            1,
            1,
        );
        t.claim(0).unwrap();
        assert_eq!(t.claim(1), None);
        t.reserve(0, 1000);
        t.commit(0, 1000);
        assert_eq!(t.finish_unknown(0), 1000);
        assert!(t.is_done());
    }

    #[test]
    fn release_returns_unwritten_work_to_the_pool() {
        let mut t = table(2 * MB);
        t.claim(0).unwrap();
        t.reserve(0, MB);
        t.commit(0, MB / 2);
        t.release(0);
        let c = t.claim(1).unwrap();
        assert_eq!(
            c,
            Claim {
                idx: 0,
                from: MB / 2,
                end: 2 * MB
            }
        );
    }

    #[test]
    fn snapshot_uses_written_positions_and_merges_finished_neighbours() {
        let mut t = table(4 * MB);
        t.claim(0).unwrap();
        let c1 = t.claim(1).unwrap();
        // Finish segment 0 completely, half of segment 1 reserved but less committed.
        let (_, g) = t.reserve(0, u64::MAX);
        t.commit(0, g);
        t.reserve(c1.idx, MB);
        t.commit(c1.idx, c1.from + MB / 2);
        let snap = t.snapshot();
        assert_eq!(snap.len(), 1, "finished neighbour merged: {snap:?}");
        assert_eq!(
            snap[0],
            Segment {
                start: 0,
                end: 4 * MB,
                pos: c1.from + MB / 2
            }
        );
        assert_eq!(t.downloaded(), 2 * MB + MB / 2);
        validate_tiling(&snap, 4 * MB).unwrap();
    }

    #[test]
    fn many_workers_eventually_finish_and_tile() {
        // Simulate 8 workers with uneven speeds draining a 100 MB file.
        let total = 100 * MB;
        let mut t = table(total);
        let mut claims: Vec<Option<Claim>> = (0..8).map(|w| t.claim(w)).collect();
        let speeds = [1u64, 2, 3, 5, 8, 13, 21, 34];
        let mut rounds = 0;
        while !t.is_done() {
            rounds += 1;
            assert!(rounds < 100_000, "did not converge");
            for w in 0..8 {
                match claims[w] {
                    Some(c) => {
                        let (off, g) = t.reserve(c.idx, speeds[w] * 64 * 1024);
                        if g > 0 {
                            t.commit(c.idx, off + g);
                        } else {
                            claims[w] = t.claim(w);
                        }
                    }
                    None => claims[w] = t.claim(w),
                }
            }
        }
        assert_eq!(t.downloaded(), total);
        validate_tiling(&t.snapshot(), total).unwrap();
    }

    #[test]
    fn tiling_validation_detects_problems() {
        let s = |start, end, pos| Segment { start, end, pos };
        assert!(validate_tiling(&[s(0, 10, 10), s(10, 20, 15)], 20).is_ok());
        assert!(validate_tiling(&[s(0, 10, 10), s(11, 20, 15)], 20).is_err());
        assert!(validate_tiling(&[s(0, 10, 10), s(9, 20, 15)], 20).is_err());
        assert!(validate_tiling(&[s(0, 10, 11)], 10).is_err());
        assert!(validate_tiling(&[s(0, 10, 10)], 11).is_err());
    }
}
