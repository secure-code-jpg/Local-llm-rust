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
    for (i, &score) in scores.iter().enumerate().skip(1) {
        if score > highest {
            highest = score;
            best = i;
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
}
