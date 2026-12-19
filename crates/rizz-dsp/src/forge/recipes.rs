//! Original periodic spectra for Forge. Build on the worker and share the
//! resulting V1 bank. Only the exact, case-sensitive recipe name is saved.
use super::tables::CYCLE;
use rustfft::{FftPlanner, num_complex::Complex};
use std::f64::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Basic,
    Vowel,
    Growl,
    Metal,
    Digital,
    Organ,
    Reese,
    Noise,
}

/// Version of the recipe identity schema itself. This is independent of the
/// per-recipe semantic revision: changing this constant never implies that
/// every recipe's mathematics changed.
pub const CATALOG_VERSION: u32 = 1;

/// Portable identity for one canonical recipe. Revision is semantic source
/// identity, not a hash of generated frames; any change to recipe mathematics,
/// harmonic count, phase behavior, seeds, normalization, mip generation or the
/// meaning of the morph position must increment it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecipeIdentity {
    pub name: &'static str,
    pub family: Family,
    pub revision: u32,
    pub catalog_version: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Recipe {
    pub name: &'static str,
    pub description: &'static str,
    pub family: Family,
    pub revision: u32,
    color: u8,
}

impl Recipe {
    pub const fn identity(&self) -> RecipeIdentity {
        RecipeIdentity {
            name: self.name,
            family: self.family,
            revision: self.revision,
            catalog_version: CATALOG_VERSION,
        }
    }
}

macro_rules! catalog {
    ($($family:ident { $($color:literal => $id:literal, $help:literal;)+ })+) => {
        pub static ALL: &[Recipe] = &[$($(Recipe {
            name: $id,
            description: $help,
            family: Family::$family,
            revision: 1,
            color: $color,
        },)+)+];
    };
}

catalog! {
    Basic {
        0 => "Basic", "A clean sine opens to a saw, then sheds its even harmonics for a square.";
        1 => "Felt Tooth", "A soft, tilted saw rounds off into a hollow pulse.";
        2 => "Side Lit", "A narrow phase bend adds a nasal edge to the rising partials.";
        3 => "Glass Pennant", "A bright mid-sweep with increasingly curved upper phases.";
        4 => "Square Sail", "A dark saw thins to a soft-edged square.";
        5 => "Needle Flag", "An airy saw opens into a sharp odd-harmonic crest.";
    }
    Vowel {
        0 => "Underpass Choir", "A low register of broad vowel peaks sweeps from A to U.";
        1 => "Velvet Mouth", "Two warm bands move together above a low fundamental.";
        2 => "Paper Tenor", "Clear, centered vowel peaks draw a bright E and I.";
        3 => "Clay Whistle", "Rounded lips give way to a narrow high whistle.";
        4 => "Skyline Alto", "Tighter peaks lift the second formant above the first.";
        5 => "Helium Arcade", "Thin upper resonances trace five high, pinched vowels.";
    }
    Growl {
        0 => "Rope Burn", "Wide teeth move slowly through an odd-to-even growl.";
        1 => "Drain Grate", "A skipping notch crosses a low resonant hump.";
        2 => "Coil Jaw", "A tightening comb snarls over a rising spectral ridge.";
        3 => "Quarry Call", "Narrow dark gaps break up a bright upper bark.";
        4 => "Split Throat", "Closely spaced teeth trade hollow and brassy accents.";
        5 => "Zip Line", "A fast-moving resonant band scrapes through tight notches.";
    }
    Metal {
        0 => "Cold Rivet", "A low pair of bell modes flexes around the root.";
        1 => "Tin Harbor", "Tuned creaks separate above a spare low tone.";
        2 => "Fork Lift", "Three narrow steel ridges drift up on a common grid.";
        3 => "Plate Rain", "High plate modes slide between neighboring harmonics.";
        4 => "Wire Chime", "Thin ringing clusters climb over a quiet root.";
        5 => "Nickel Frost", "An icy, stretched high register of sliding partials.";
    }
    Digital {
        0 => "Two Rungs", "A coarse four-level spectrum with a moving top octave.";
        1 => "Pixel Kite", "Eight amplitude steps peel back a jagged band edge.";
        2 => "Byte Pebble", "A stepped ripple travels through a sixteen-level spectrum.";
        3 => "Amber Cursor", "Fine quantized peaks jump between midrange bins.";
        4 => "Grid Runner", "A bright staircase extends toward the highest partials.";
        5 => "Raster Bloom", "Small amplitude increments reveal a dense high shimmer.";
    }
    Organ {
        0 => "Quiet Nave", "A flute registration grows into a stack of octaves.";
        1 => "Portico", "Soft thirds and fifths enter between the main pipes.";
        2 => "Blue Shutters", "An overtone stop steps over a sturdy low octave.";
        3 => "Sunlit Loft", "Upper mixture stops open in paired steps.";
        4 => "Gold Keys", "Bright fifths step above a warmer row of pipes.";
        5 => "Floodlit Hall", "A spacious high registration fills out to a full chord tone.";
    }
    Reese {
        0 => "Slow Braid", "Two close saw copies open gently around a solid center.";
        1 => "Rubber Rail", "A soft double notch travels down a saw stack.";
        2 => "Southbound", "Wider phase spacing hollows the lower mids.";
        3 => "Storm Cable", "Three bright strands separate across the upper partials.";
        4 => "Harbor Freight", "A heavy center meets broad, shifting cancellations.";
        5 => "Low Voltage", "A wide saw stack sweeps a dense comb toward the root.";
    }
    Noise {
        0 => "Sand Tray", "A narrow cloud rises gently out of the low mids.";
        1 => "Library Air", "A soft swept band of fine-grained air.";
        2 => "Night Gravel", "A wider cloud of seeded grains sweeps upward.";
        3 => "Steam Tunnel", "A broad rush of harmonics opens into a hiss.";
        4 => "Cloud Break", "A thick moving noise band reaches the top register.";
        5 => "White Rapids", "A bright, fast sweep of very wide irregular bands.";
    }
}

pub fn find(name: &str) -> Option<&'static Recipe> {
    ALL.iter().find(|r| r.name == name)
}

pub fn identity(name: &str) -> Option<RecipeIdentity> {
    find(name).map(Recipe::identity)
}

fn bell(x: f64, center: f64, width: f64) -> f64 {
    (-0.5 * ((x - center) / width).powi(2)).exp()
}

impl Recipe {
    /// Return signed sine amplitude and phase (radians) at integer harmonic k.
    /// The centers of peaks may be fractional, but oscillations never are.
    fn partial(&self, k: usize, t: f64) -> (f64, f64) {
        let h = k as f64;
        let c = f64::from(self.color);
        let odd = k % 2 == 1;
        match self.family {
            Family::Basic => {
                let tilt = [1., 1.25, 1., 0.85, 1.5, 0.75][self.color as usize];
                let gate = if k == 1 {
                    1.
                } else if odd {
                    (2. * t).min(1.)
                } else {
                    1. - (2. * t - 1.).abs()
                };
                let bend = 0.25 * c * (0.4 * (h - 1.) * t).sin();
                (gate / h.powf(tilt), bend)
            }
            Family::Vowel => {
                // A, E, I, O, U. Anchor the two bands in harmonic coordinates.
                let vowels = [[8., 12.], [5., 19.], [3., 24.], [5., 9.], [3., 7.]];
                let step = 4. * t;
                let i = (step as usize).min(3);
                let center = |j: usize| {
                    let a = vowels[i][j];
                    (a + (vowels[i + 1][j] - a) * (step - i as f64)) * (0.7 + 0.15 * c)
                };
                let width = 1.45 - 0.16 * c;
                (
                    0.2 / h + bell(h, center(0), width) + 0.68 * bell(h, center(1), 1.4 * width),
                    0.,
                )
            }
            Family::Growl => {
                let teeth = ((0.11 + 0.04 * c) * h + t * PI).cos().powi(2);
                let body = 0.4 / h + bell(h, 3. + (14. + 5. * c) * t, 4.);
                let mouth = if odd { 1. - t } else { t };
                (body * teeth * (0.1 + mouth), 0.)
            }
            Family::Metal => {
                let p = (2.2 + c) * (1. + 2.7 * t);
                let peaks = bell(h, p, 0.48)
                    + 0.75 * bell(h, 2.37 * p, 0.65)
                    + 0.52 * bell(h, 4.14 * p, 0.8);
                (if k == 1 { 0.44 - 0.05 * c } else { peaks }, 0.13 * h)
            }
            Family::Digital => {
                let levels = f64::from((1_u16 << (self.color + 2)) - 1);
                let amp = (0.62 + 0.38 * (0.7 * h + TAU * t).cos()) / h.sqrt();
                let edge = 4. + (18. + 17. * c) * t;
                let gated = if h <= edge { amp } else { 0. };
                ((levels * gated).round() / levels, 0.)
            }
            Family::Organ => {
                const PIPES: [usize; 9] = [1, 2, 4, 3, 8, 6, 5, 12, 16];
                let Some(stop) = PIPES.iter().position(|&pipe| pipe == k) else {
                    return (0., 0.);
                };
                let open = stop <= (8. * t) as usize;
                let shade = (1. + 0.5 * ((c + 1.) * h).sin()) / h.powf(0.9 - 0.1 * c);
                (if open { shade } else { 0. }, 0.)
            }
            Family::Reese => {
                // Symmetric phase-spaced copies. Detuning belongs to V1 unison.
                let width = (0.005 + 0.055 * t) * (1. + 0.32 * c);
                let pair = (TAU * width * h).cos();
                ((0.55 + 0.9 * pair) / h, 0.)
            }
            Family::Noise => {
                // Stable phase per harmonic across frames avoids zippering.
                let mut x = (k as u32 | (u32::from(self.color) << 16)).wrapping_mul(0x9e37_79b9);
                x = (x ^ (x >> 16)).wrapping_mul(0x85eb_ca6b);
                let p = f64::from(x) / 4294967296.;
                let band = bell(h, 7. + (42. + 16. * c) * t, (3. + 2. * c) * (1. + t));
                ((0.4 + 0.6 * p) * band, TAU * p)
            }
        }
    }

    /// Nine normalized periodic frames. Worker only; feed to `Tables::build`.
    pub fn frames(&self) -> Vec<[f32; CYCLE]> {
        let fft = FftPlanner::<f64>::new().plan_fft_inverse(CYCLE);
        let mut bins = vec![Complex::default(); CYCLE];
        let mut output = Vec::with_capacity(9);
        for step in 0..=8 {
            bins.fill(Complex::default());
            for k in 1..=192 {
                let (amp, phase) = self.partial(k, f64::from(step) / 8.);
                let p = Complex::new(amp * phase.sin(), -amp * phase.cos());
                bins[k] = p;
                bins[CYCLE - k] = p.conj();
            }
            fft.process(&mut bins);
            let peak = bins.iter().map(|x| x.re.abs()).fold(0., f64::max);
            output.push(std::array::from_fn(|i| (bins[i].re / peak) as f32));
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::tables::{TableBank, Tables};
    use std::collections::HashSet;

    #[test]
    fn v1_recipe_identity_catalog_is_pinned_without_generating_frames() {
        const V1: &[(&str, Family)] = &[
            ("Basic", Family::Basic),
            ("Felt Tooth", Family::Basic),
            ("Side Lit", Family::Basic),
            ("Glass Pennant", Family::Basic),
            ("Square Sail", Family::Basic),
            ("Needle Flag", Family::Basic),
            ("Underpass Choir", Family::Vowel),
            ("Velvet Mouth", Family::Vowel),
            ("Paper Tenor", Family::Vowel),
            ("Clay Whistle", Family::Vowel),
            ("Skyline Alto", Family::Vowel),
            ("Helium Arcade", Family::Vowel),
            ("Rope Burn", Family::Growl),
            ("Drain Grate", Family::Growl),
            ("Coil Jaw", Family::Growl),
            ("Quarry Call", Family::Growl),
            ("Split Throat", Family::Growl),
            ("Zip Line", Family::Growl),
            ("Cold Rivet", Family::Metal),
            ("Tin Harbor", Family::Metal),
            ("Fork Lift", Family::Metal),
            ("Plate Rain", Family::Metal),
            ("Wire Chime", Family::Metal),
            ("Nickel Frost", Family::Metal),
            ("Two Rungs", Family::Digital),
            ("Pixel Kite", Family::Digital),
            ("Byte Pebble", Family::Digital),
            ("Amber Cursor", Family::Digital),
            ("Grid Runner", Family::Digital),
            ("Raster Bloom", Family::Digital),
            ("Quiet Nave", Family::Organ),
            ("Portico", Family::Organ),
            ("Blue Shutters", Family::Organ),
            ("Sunlit Loft", Family::Organ),
            ("Gold Keys", Family::Organ),
            ("Floodlit Hall", Family::Organ),
            ("Slow Braid", Family::Reese),
            ("Rubber Rail", Family::Reese),
            ("Southbound", Family::Reese),
            ("Storm Cable", Family::Reese),
            ("Harbor Freight", Family::Reese),
            ("Low Voltage", Family::Reese),
            ("Sand Tray", Family::Noise),
            ("Library Air", Family::Noise),
            ("Night Gravel", Family::Noise),
            ("Steam Tunnel", Family::Noise),
            ("Cloud Break", Family::Noise),
            ("White Rapids", Family::Noise),
        ];
        assert_eq!(ALL.len(), V1.len());
        for (recipe, &(name, family)) in ALL.iter().zip(V1) {
            assert_eq!(recipe.name, name);
            assert_eq!(recipe.family, family);
            assert_eq!(
                recipe.revision, 1,
                "{} must pin its v1 semantic revision",
                name
            );
            let identity = recipe.identity();
            assert_eq!(identity.name, name);
            assert_eq!(identity.family, family);
            assert_eq!(identity.revision, 1);
            assert_ne!(identity.revision, 0, "semantic revisions must be nonzero");
            assert_eq!(identity.catalog_version, CATALOG_VERSION);
            assert_eq!(super::identity(name), Some(identity));
        }
    }

    #[test]
    fn distinct_periodic_recipes_have_no_dc_and_build_all_mip_levels() {
        let mut names = HashSet::new();
        let mut shapes = HashSet::new();
        assert!(ALL.len() >= 48);
        assert!(find("basic").is_none());
        for recipe in ALL {
            assert!(names.insert(recipe.name));
            assert!(!recipe.description.is_empty());
            let start = std::time::Instant::now();
            let frames = recipe.frames();
            let table = Tables::build(&frames).unwrap();
            let elapsed = start.elapsed();
            if !cfg!(debug_assertions) {
                eprintln!("{} {elapsed:?}", recipe.name);
                assert!(
                    elapsed.as_secs_f64() < 0.050,
                    "{}: {elapsed:?}",
                    recipe.name
                );
            }
            let signature: Vec<_> = frames
                .iter()
                .flat_map(|f| f.iter().step_by(31).map(|x| x.to_bits()))
                .collect();
            assert!(shapes.insert(signature), "duplicate bank {}", recipe.name);
            assert_ne!(frames.first(), frames.last(), "{}", recipe.name);
            for (i, frame) in frames.iter().enumerate() {
                assert!(frame.iter().all(|x| x.is_finite() && x.abs() <= 1.));
                assert!(frame.iter().any(|x| x.abs() > 0.99));
                let dc = frame.iter().map(|&x| f64::from(x)).sum::<f64>() / CYCLE as f64;
                assert!(dc.abs() < 1e-7, "{} frame {i}: {dc}", recipe.name);
                for step in [0.0001, 0.01, 0.1, 0.25] {
                    assert!(table.sample(0.9999, i as f32 / 8., step).is_finite());
                }
            }
        }
    }

    #[test]
    fn basic_passes_through_sine_saw_and_square_in_order() {
        let bank = find("Basic").unwrap().frames();
        let magnitude = |frame: usize, harmonic: usize| {
            bank[frame]
                .iter()
                .enumerate()
                .map(|(i, &x)| f64::from(x) * (TAU * (i * harmonic) as f64 / CYCLE as f64).sin())
                .sum::<f64>()
        };
        for (frame, second, third) in [(0, 0., 0.), (4, 0.5, 1. / 3.), (8, 0., 1. / 3.)] {
            let root = magnitude(frame, 1);
            assert!(root > 100.);
            assert!((magnitude(frame, 2) / root - second).abs() < 1e-6);
            assert!((magnitude(frame, 3) / root - third).abs() < 1e-6);
        }
    }
}
