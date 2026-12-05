use telemetry_format::EditRange;

pub fn normalize_edits(edits: &[EditRange], fallback_duration_us: u64) -> Vec<EditRange> {
    let mut out: Vec<EditRange> = edits
        .iter()
        .copied()
        .filter(|e| e.src_out_us > e.src_in_us)
        .collect();
    if out.is_empty() && fallback_duration_us > 0 {
        out.push(EditRange {
            src_in_us: 0,
            src_out_us: fallback_duration_us,
        });
    }
    out.sort_by_key(|e| (e.src_in_us, e.src_out_us));
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CfrExportSchedule {
    pub fps: u32,
    pub spans: Vec<EditRange>,
    pub total_duration_us: u64,
    pub total_frames: u64,
}

impl CfrExportSchedule {
    pub fn from_edits(
        edits: &[EditRange],
        fallback_duration_us: u64,
        fps: u32,
    ) -> Result<Self, String> {
        if fps == 0 {
            return Err("export FPS must be greater than zero".to_string());
        }
        let spans = normalize_edits(edits, fallback_duration_us);
        if spans.is_empty() {
            return Err("export has zero kept duration after applying edits[]".to_string());
        }
        let total_duration_us: u64 = spans
            .iter()
            .map(|s| s.src_out_us.saturating_sub(s.src_in_us))
            .sum();
        if total_duration_us == 0 {
            return Err("export total duration is zero".to_string());
        }

        let total_frames =
            ((u128::from(total_duration_us) * u128::from(fps) + 500_000) / 1_000_000).max(1) as u64;
        Ok(Self {
            fps,
            spans,
            total_duration_us,
            total_frames,
        })
    }

    pub fn output_time_us_for_frame(&self, frame_idx: u64) -> u64 {
        ((u128::from(frame_idx) * 1_000_000 + u128::from(self.fps) / 2) / u128::from(self.fps))
            as u64
    }

    pub fn source_time_us_for_frame(&self, frame_idx: u64) -> u64 {
        let mut remaining = self.output_time_us_for_frame(frame_idx);
        for (i, span) in self.spans.iter().enumerate() {
            let span_len = span.src_out_us.saturating_sub(span.src_in_us);
            let is_last = i + 1 == self.spans.len();
            if remaining < span_len || is_last {
                let offset = remaining.min(span_len.saturating_sub(1));
                return span.src_in_us.saturating_add(offset);
            }
            remaining = remaining.saturating_sub(span_len);
        }
        self.spans
            .last()
            .map_or(0, |s| s.src_out_us.saturating_sub(1))
    }

    pub fn max_source_time_us(&self) -> u64 {
        self.spans.last().map_or(0, |s| s.src_out_us)
    }
}

pub trait HasPtsUs {
    fn pts_us(&self) -> u64;
}

pub struct SourceFrameSelector<T> {
    current: Option<T>,
    next: Option<T>,
    eof: bool,
    emitted_any: bool,
}

impl<T> Default for SourceFrameSelector<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> SourceFrameSelector<T> {
    pub fn new() -> Self {
        Self {
            current: None,
            next: None,
            eof: false,
            emitted_any: false,
        }
    }
}

impl<T: HasPtsUs> SourceFrameSelector<T> {
    pub fn select_for<E, F>(
        &mut self,
        target_src_us: u64,
        mut pull_next: F,
    ) -> Result<Option<(&T, bool)>, E>
    where
        F: FnMut() -> Result<Option<T>, E>,
    {
        let mut changed = false;

        if self.current.is_none() && !self.eof {
            match pull_next()? {
                Some(first) => {
                    self.current = Some(first);
                    changed = true;
                }
                None => {
                    self.eof = true;
                    return Ok(None);
                }
            }
        }

        while !self.eof {
            if self.next.is_none() {
                match pull_next()? {
                    Some(frame) => self.next = Some(frame),
                    None => {
                        self.eof = true;
                        break;
                    }
                }
            }

            if let Some(ref peek) = self.next {
                if peek.pts_us() <= target_src_us {
                    self.current = self.next.take();
                    changed = true;
                } else {
                    break;
                }
            }
        }

        if !self.emitted_any && self.current.is_some() {
            self.emitted_any = true;
            changed = true;
        }

        Ok(self.current.as_ref().map(|f| (f, changed)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct StubFrame {
        id: u32,
        pts_us: u64,
    }

    impl HasPtsUs for StubFrame {
        fn pts_us(&self) -> u64 {
            self.pts_us
        }
    }

    #[test]
    fn cfr_schedule_maps_trimmed_and_cut_edits_cleanly() {
        let edits = vec![
            EditRange {
                src_in_us: 1_400_000,
                src_out_us: 2_200_000,
            },
            EditRange {
                src_in_us: 200_000,
                src_out_us: 900_000,
            },
        ];
        let sched = CfrExportSchedule::from_edits(&edits, 2_500_000, 60).unwrap();
        assert_eq!(sched.total_duration_us, 1_500_000);
        assert_eq!(sched.total_frames, 90);
        assert_eq!(sched.source_time_us_for_frame(0), 200_000);

        assert_eq!(sched.source_time_us_for_frame(42), 1_400_000);

        assert_eq!(sched.source_time_us_for_frame(89), 2_183_333);

        for f in 1..sched.total_frames {
            assert!(
                sched.source_time_us_for_frame(f) > sched.source_time_us_for_frame(f - 1),
                "non-monotonic source_time at frame {f}"
            );
        }
    }

    #[test]
    fn cfr_schedule_falls_back_to_full_recording_when_edits_empty() {
        let sched = CfrExportSchedule::from_edits(&[], 1_000_000, 30).unwrap();
        assert_eq!(sched.total_frames, 30);
        assert_eq!(sched.source_time_us_for_frame(0), 0);
        assert_eq!(sched.source_time_us_for_frame(15), 500_000);
    }

    #[test]
    fn source_frame_selector_holds_last_vfr_frame_and_flags_changes() {
        let mut iter = vec![
            StubFrame { id: 0, pts_us: 0 },
            StubFrame {
                id: 1,
                pts_us: 100_000,
            },
            StubFrame {
                id: 2,
                pts_us: 500_000,
            },
        ]
        .into_iter();
        let mut sel = SourceFrameSelector::new();
        let mut pull = || -> Result<Option<StubFrame>, ()> { Ok(iter.next()) };

        let (f, ch) = sel.select_for(0, &mut pull).unwrap().unwrap();
        assert_eq!((f.id, ch), (0, true));

        let (f, ch) = sel.select_for(33_333, &mut pull).unwrap().unwrap();
        assert_eq!((f.id, ch), (0, false));

        let (f, ch) = sel.select_for(100_000, &mut pull).unwrap().unwrap();
        assert_eq!((f.id, ch), (1, true));

        let (f, ch) = sel.select_for(300_000, &mut pull).unwrap().unwrap();
        assert_eq!((f.id, ch), (1, false));

        let (f, ch) = sel.select_for(750_000, &mut pull).unwrap().unwrap();
        assert_eq!((f.id, ch), (2, true));
        let (f, ch) = sel.select_for(900_000, &mut pull).unwrap().unwrap();
        assert_eq!((f.id, ch), (2, false));
    }
}
