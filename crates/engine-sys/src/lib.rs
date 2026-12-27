//! The only crate allowed to own native inference objects.
#![deny(unsafe_code)]
#[allow(unsafe_code)]
mod ffi;
mod memory;
pub use ffi::{Engine, Token};

// Avoid building a full token/score/probability array for every generated
// token. Match llama.cpp's greedy sampler, including first-index ties.
fn greedy(scores: &[f32]) -> Option<i32> {
    let mut highest = *scores.first()?;
    let mut best = 0;
    // A non-short-circuit comparison lets the compiler check a whole
    // block with vector instructions. Only scan contenders in index order.
    const BLOCK: usize = 128;
    for (block, chunk) in scores.chunks(BLOCK).enumerate() {
        if chunk.len() == BLOCK && !chunk.iter().fold(false, |found, &s| found | (s > highest)) {
            continue;
        }
        for (i, &score) in chunk.iter().enumerate() {
            if score > highest {
                highest = score;
                best = block * BLOCK + i;
            }
        }
    }
    i32::try_from(best).ok()
}

#[test]
fn greedy_keeps_the_first_maximum() {
    assert_eq!(greedy(&[]), None);
    assert_eq!(greedy(&[-1.0]), Some(0));
    assert_eq!(greedy(&[-4.0, -2.0, -2.0, -3.0]), Some(1));
    assert_eq!(greedy(&[0.0, f32::NAN, 1.0]), Some(2));
    let mut scores = [-1.0; 257];
    scores[64] = f32::NAN;
    scores[127] = 1.0;
    scores[128] = 1.0;
    assert_eq!(greedy(&scores), Some(127));
    scores[256] = 2.0;
    assert_eq!(greedy(&scores), Some(256));
    scores[0] = f32::NAN;
    assert_eq!(greedy(&scores), Some(0));
}
