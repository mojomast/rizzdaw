//! One forward sampler voice on the engine clock. Keep the verified stereo PCM
//! from `sampler_pcm_job` in the host's resident bank, retired off the callback.
//! The cursor owns no audio and can be replaced in a fixed voice slot.

use super::MAX_FRAMES;
use std::ops::Range;

// Q22.42 fits the entire bank plus one step of overshoot. Quantize the ratio
// once, never the loop duration or the remainder carried across a wrap.
const FRAME: u64 = 1 << 42;
const MIN_FRAMES: usize = 16;
const _: () = assert!(MAX_FRAMES + 4 < 1 << 22);

#[derive(Clone, Copy, Debug)]
pub struct Playback {
    frames: usize,
    phase: u64,
    step: u64,
    end: usize,
    loop_start: Option<usize>,
    fade: usize,
    wrapped: bool,
}

impl Playback {
    /// Both ranges are half-open frame coordinates in `pcm`. Play from
    /// `source.start` through the attack once, then repeat `loop_range`, or
    /// play the whole source once if looping is off. `tune` is in semitones;
    /// MIDI key minus root plus tune must lie within two octaves of unity.
    /// `crossfade` is frames **per side**, zero for a hard wrap. Ignored for
    /// one-shots. No PCM scan or ownership transfer, even on error.
    pub fn new(
        pcm: &[[f32; 2]],
        source: Range<usize>,
        root: u8,
        key: u8,
        tune: f32,
        loop_range: Option<Range<usize>>,
        crossfade: usize,
    ) -> Result<Self, &'static str> {
        if pcm.len() > MAX_FRAMES || source.end > pcm.len() || source.len() < MIN_FRAMES {
            return Err("Select at least 16 frames inside a bank of at most 3,000,000 frames");
        }
        let pitch = f64::from(key) - f64::from(root) + f64::from(tune);
        if root > 127
            || key > 127
            || !(-24.0..=24.0).contains(&tune)
            || !(-24.0..=24.0).contains(&pitch)
        {
            return Err("Use MIDI notes 0–127 and tuning and total pitch within ±24 semitones");
        }
        let (loop_start, end, fade) = match loop_range {
            Some(range) => {
                if range.start < source.start || range.end > source.end || range.len() < MIN_FRAMES
                {
                    return Err("Choose a loop of at least 16 frames inside the source");
                }
                if crossfade > range.len() / 2 {
                    return Err("Crossfade cannot exceed half the loop");
                }
                (Some(range.start), range.end, crossfade)
            }
            None => (None, source.end, 0),
        };
        Ok(Self {
            frames: pcm.len(),
            phase: source.start as u64 * FRAME,
            step: ((pitch / 12.).exp2() * FRAME as f64).round() as u64,
            end,
            loop_start,
            fade,
            wrapped: false,
        })
    }

    /// Pass the same bank on every call. Returns `None` at one-shot EOF or
    /// for a length mismatch or invalid tap. The host checks bank identity
    /// and applies gain and note gates.
    pub fn next_frame(&mut self, pcm: &[[f32; 2]]) -> Option<[f32; 2]> {
        let i = (self.phase / FRAME) as usize;
        if pcm.len() != self.frames || i >= self.end {
            return None;
        }
        let mut frame = self.tap(pcm, i, self.wrapped)?;
        let fraction = self.phase % FRAME;
        if fraction != 0 {
            // As in Rack, linearly interpolate stereo with one shared phase.
            // Lookahead at the exclusive edge must wrap or hold, never leak.
            let next = if i + 1 < self.end {
                self.tap(pcm, i + 1, self.wrapped)?
            } else if let Some(start) = self.loop_start {
                self.tap(pcm, start, true)?
            } else {
                frame
            };
            frame = blend(frame, next, fraction as f32 / FRAME as f32);
        }
        self.phase += self.step;
        if let Some(start) = self.loop_start
            && self.phase >= self.end as u64 * FRAME
        {
            // At most four frames per step, at least sixteen per loop.
            self.phase -= (self.end - start) as u64 * FRAME;
            self.wrapped = true;
        }
        Some(frame)
    }

    /// Overwrite a caller-owned block, silencing the remainder at EOF.
    /// Returns the number of source-derived output frames.
    pub fn render(&mut self, pcm: &[[f32; 2]], out: &mut [[f32; 2]]) -> usize {
        let mut written = 0;
        for dst in out.iter_mut() {
            let Some(frame) = self.next_frame(pcm) else {
                break;
            };
            *dst = frame;
            written += 1;
        }
        if let Some(tail) = out.get_mut(written..) {
            tail.fill([0.; 2]);
        }
        written
    }

    // Crossfade mirrored pairs *inside* the loop. The last and first frames
    // meet at their mean, then the returning head fades back to dry. Unlike
    // consuming the head during overlap, this preserves the full loop period.
    // Leave the original attack untouched on the first pass.
    fn tap(&self, pcm: &[[f32; 2]], i: usize, wrapped: bool) -> Option<[f32; 2]> {
        let dry = read(pcm, i)?;
        if self.fade == 0 {
            return Some(dry);
        }
        let start = self.loop_start?;
        let tail = self.end - 1 - i;
        let (distance, opposite) = if tail < self.fade {
            (tail, start + tail)
        } else if wrapped && (start..start + self.fade).contains(&i) {
            (i - start, self.end - 1 - (i - start))
        } else {
            return Some(dry);
        };
        let wet = read(pcm, opposite)?;
        let weight = 0.5 * (1. - distance as f32 / self.fade as f32);
        Some(blend(dry, wet, weight))
    }
}

fn read(pcm: &[[f32; 2]], i: usize) -> Option<[f32; 2]> {
    let [l, r] = *pcm.get(i)?;
    // Same level contract as checked_frame, without constructing an anyhow
    // error on the audio thread if given an invalid bank.
    (l.abs() <= 32. && r.abs() <= 32.).then_some([l, r])
}

fn blend([l, r]: [f32; 2], [a, b]: [f32; 2], t: f32) -> [f32; 2] {
    [l * (1. - t) + a * t, r * (1. - t) + b * t]
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_engine::alloc_guard;

    #[test]
    fn root_bypass_is_bit_exact_and_one_shot_holds_the_last_frame() {
        let mut pcm = [[f32::NAN; 2]; 32];
        for (i, dst) in pcm[7..23].iter_mut().enumerate() {
            *dst = [i as f32, -(i as f32) / 2.];
        }
        let mut voice = Playback::new(&pcm, 7..23, 47, 47, 0., None, 4).unwrap();
        let mut out = [[9.; 2]; 33];
        assert_eq!(voice.render(&pcm, &mut out), 16);
        for (got, want) in out.iter().zip(&pcm[7..23]) {
            assert_eq!(got.map(f32::to_bits), want.map(f32::to_bits));
        }
        assert_eq!(out[16..], [[0.; 2]; 17]);
        assert_eq!(voice.next_frame(&pcm), None);
        let mut low = Playback::new(&pcm, 7..23, 47, 35, 0., None, 0).unwrap();
        assert_eq!(low.render(&pcm, &mut out), 32);
        assert_eq!(out[1], [0.5, -0.25]);
        assert_eq!(out[31], [15., -7.5]);
        let mut high = Playback::new(&pcm, 7..23, 47, 59, 0., None, 0).unwrap();
        assert_eq!(high.render(&pcm, &mut out), 8);
        assert_eq!(out[7], [14., -7.]);
    }

    #[test]
    fn asymmetric_seam_blends_both_sides_without_touching_attack_or_neighbors() {
        let mut pcm = [[f32::NAN; 2]; 32];
        pcm[2..6].fill([3., -2.]);
        pcm[6..14].fill([1., -0.25]);
        pcm[14..22].fill([-0.5, 0.75]);
        let mut voice = Playback::new(&pcm, 2..29, 60, 60, 0., Some(6..22), 4).unwrap();
        let mut out = [[0.; 2]; 52];
        assert_eq!(voice.render(&pcm, &mut out), 52);
        assert_eq!(out[..16], pcm[2..18]);
        assert_eq!(out[17], [-0.125, 0.5]);
        assert_eq!(out[19], [0.25, 0.25]);
        assert_eq!(out[20], out[19]);
        assert_eq!(out[22], [0.625, 0.]);
        assert_eq!(out[24], [1., -0.25]);
        assert_eq!(out[20..36], out[36..52]);

        let mut bypass = Playback::new(&pcm, 2..29, 60, 60, 0., Some(6..22), 0).unwrap();
        assert_eq!(bypass.render(&pcm, &mut out), 52);
        assert_eq!(out[..20], pcm[2..22]);
        assert_eq!(out[20..36], pcm[6..22]);
        assert_eq!(out[36..52], pcm[6..22]);

        let mut dry = Playback::new(&pcm, 2..29, 60, 48, 0., Some(6..22), 0).unwrap();
        assert_eq!(dry.render(&pcm, &mut out), 52);
        assert_eq!(out[38], [-0.5, 0.75]);
        assert_eq!(out[39], [0.25, 0.25]);
        assert_eq!(out[40], [1., -0.25]);
    }

    #[test]
    fn fractional_pitch_preserves_overshoot_across_thousands_of_repeats() {
        // +3 semitones and +0.5 fine tune. An independent absolute-time ramp
        // catches rounding even a small fraction of a frame on every wrap.
        let pcm: [_; 37] = std::array::from_fn(|i| [i as f32 / 64., -(i as f32) / 128.]);
        let mut voice = Playback::new(&pcm, 2..37, 61, 64, 0.5, Some(5..34), 4).unwrap();
        for n in 0..120_000 {
            let got = voice.next_frame(&pcm).unwrap();
            let phase = 2. + f64::from(n) * 1.224_053_543_304_655_3;
            let x = 5. + (phase - 5.).rem_euclid(29.);
            if (9.0..29.0).contains(&x) {
                assert!((f64::from(got[0]) - x / 64.).abs() < 1e-6);
                assert_eq!(got[1], -0.5 * got[0]);
            }
        }
    }

    #[test]
    fn partition_invariant_without_callback_allocation_or_disposal() {
        assert!(alloc_guard::is_installed());
        assert!(!std::mem::needs_drop::<Playback>());
        let pcm: [_; 257] = std::array::from_fn(|i| [(i % 7) as f32, -(i as f32) / 512.]);
        let render = |block| {
            let mut out = vec![[0.; 2]; 8191];
            alloc_guard::assert_no_alloc(|| {
                let mut voice =
                    Playback::new(&pcm, 11..251, 63, 70, -0.25, Some(38..237), 27).unwrap();
                for chunk in out.chunks_mut(block) {
                    assert_eq!(voice.render(&pcm, chunk), chunk.len());
                }
            });
            out
        };
        assert_eq!(render(127), render(512));
    }

    #[test]
    fn rejects_tiny_crossed_outside_or_excessive_settings() {
        let pcm = [[0.; 2]; 64];
        for range in [3..18, 8..8, 0..65, usize::MAX..usize::MAX] {
            assert!(Playback::new(&pcm, range, 60, 60, 0., None, 0).is_err());
        }
        for range in [3..24, 8..23, 29..61, 9..usize::MAX] {
            assert!(Playback::new(&pcm, 4..60, 60, 60, 0., Some(range), 0).is_err());
        }
        for (root, key, tune) in [
            (128, 126, 0.),
            (127, 128, 0.),
            (60, 60, f32::NAN),
            (60, 84, 0.1),
        ] {
            assert!(Playback::new(&pcm, 0..64, root, key, tune, None, 0).is_err());
        }
        let voice = |fade| Playback::new(&pcm, 0..64, 60, 84, 0., Some(5..21), fade);
        assert!(voice(usize::MAX).is_err());
        assert!(voice(9).is_err());
        assert_eq!(voice(8).unwrap().next_frame(&pcm[..63]), None);
    }
}
