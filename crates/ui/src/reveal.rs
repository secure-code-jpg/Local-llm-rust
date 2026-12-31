//! Track the displayed prefix of the live answer. Never queue, sleep or pace inference.
use std::time::Duration;

const FRAME: Duration = Duration::from_millis(25);

pub(super) struct Reveal {
    shown: usize,
    measured: usize,
    next: Duration,
    stride: usize,
}

impl Reveal {
    pub fn new(shown: usize, now: Duration) -> Self {
        Self {
            shown,
            measured: shown,
            next: now,
            stride: 1,
        }
    }

    // Drain a burst in at most ten paints. Keep the same stride until
    // caught up, increasing it if more text arrives faster than we paint.
    pub fn advance(&mut self, text: &str, cited: bool, now: Duration) -> (usize, Option<Duration>) {
        let Some(rest) = text.get(self.shown..) else {
            return (text.len(), None);
        };
        if self.next > now {
            return (self.shown, Some(self.next - now));
        }
        // The answer only grows. A shrinking remainder cannot increase the stride.
        if text.len() != self.measured {
            self.measured = text.len();
            if rest.len().div_ceil(10) > self.stride {
                self.stride = self.stride.max(rest.chars().count().div_ceil(10));
            }
        }
        let mut chars = rest.chars();
        for _ in 0..self.stride {
            match chars.next() {
                // The citation filter emits only complete one-digit markers.
                Some('[') if cited => {
                    chars.nth(1);
                }
                Some(_) => (),
                None => break,
            }
        }
        self.shown = text.len() - chars.as_str().len();
        self.next = now.saturating_add(FRAME);
        (self.shown, (self.shown < text.len()).then_some(FRAME))
    }
}

#[test]
fn bursts_drain_without_splitting_unicode_or_citations() {
    let mut reveal = Reveal::new(0, Duration::ZERO);
    let mut text = String::from("🌍[2]abc");
    assert_eq!(
        reveal.advance(&text, true, Duration::ZERO),
        (4, Some(FRAME))
    );
    assert_eq!(reveal.advance(&text, true, Duration::ZERO).0, 4);
    assert_eq!(reveal.advance(&text, true, FRAME).0, 7);
    text.push_str(&"é".repeat(512));
    let mut previous = 7;
    for i in 2..=11 {
        let (shown, more) = reveal.advance(&text, true, FRAME * i);
        assert!(shown > previous && text.is_char_boundary(shown));
        if more.is_none() {
            assert_eq!(shown, text.len());
            return;
        }
        previous = shown;
    }
    panic!("burst failed to drain");
}
