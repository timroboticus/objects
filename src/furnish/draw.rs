//! Random draws for furnishing.

use super::*;

/// Uniform, or from a triangle around a typical value.
pub fn triangle(rng: &mut ChaCha8Rng, (low, typical, high): (f32, f32, f32)) -> f32 {
    if high <= low {
        return low;
    }
    let u: f32 = rng.random();
    let split = (typical - low) / (high - low);
    if u < split {
        low + ((high - low) * (typical - low) * u).sqrt()
    } else {
        high - ((high - low) * (high - typical) * (1.0 - u)).sqrt()
    }
}

pub fn between(rng: &mut ChaCha8Rng, (low, high): (f32, f32)) -> f32 {
    if high > low {
        rng.random_range(low..high)
    } else {
        low
    }
}

pub(super) fn count(rng: &mut ChaCha8Rng, (low, high): (u8, u8)) -> usize {
    rng.random_range(low..=high.max(low)) as usize
}

pub(super) fn weighted<'a, T>(rng: &mut ChaCha8Rng, choices: &'a [(f32, T)]) -> &'a T {
    let total: f32 = choices.iter().map(|c| c.0).sum();
    let mut u = rng.random::<f32>() * total;
    for (w, c) in choices {
        if u < *w {
            return c;
        }
        u -= w;
    }
    &choices.last().expect("not empty").1
}
