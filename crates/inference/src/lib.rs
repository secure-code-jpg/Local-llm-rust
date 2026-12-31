#![forbid(unsafe_code)]
use local_llm_core::cpu::Finish;
use storage::Thinking;
fn normalize(s: &str, thinking: Thinking) -> &str {
    if thinking == Thinking::ModelDefault {
        s
    } else {
        s.trim()
    }
}

const USER: &str = "<|im_start|>user\n";
const ASSISTANT: &str = "<|im_end|>\n<|im_start|>assistant\n";
const END: &str = "<|im_end|>\n";

/// Text-only subset of the reviewed templates. A special token can never be
/// smuggled into a role or generation boundary by a user or previous answer.
fn format_turn(
    buf: &mut String,
    thinking: Thinking,
    user: &str,
    answer: Option<&str>,
) -> Result<(), Finish> {
    let clean = |text: &str| {
        !text.contains("<|") && !text.contains("<think>") && !text.contains("</think>")
    };
    if !clean(user) || !answer.is_none_or(clean) {
        return Err(Finish::InvalidText);
    }
    buf.clear();
    buf.push_str(USER);
    buf.push_str(normalize(user, thinking));
    buf.push_str(ASSISTANT);
    // Completed direct answers must replay the same empty thinking marker
    // and answer whitespace that were actually fed to the model.
    if thinking == Thinking::Off {
        buf.push_str("<think>\n\n</think>\n\n");
    }
    if let Some(answer) = answer {
        buf.push_str(answer);
        buf.push_str(END);
    } else if thinking == Thinking::On {
        buf.push_str("<think>\n");
    }
    Ok(())
}

/// Each segment starts with a special token, so BPE never crosses a boundary.
/// Fill one fixed token buffer newest first, then restore chronological order.
pub fn prompt<T>(
    buffer: &mut [T],
    thinking: Thinking,
    question: &str,
    history: &[(String, String)],
    mut tokenize: impl FnMut(&str, &mut [T]) -> Option<usize>,
) -> Result<(usize, bool), Finish> {
    let mut text = String::new();
    let mut used = 0;
    let current = std::iter::once((question, None));
    let prior = history
        .iter()
        .rev()
        .map(|(q, a)| (q.as_str(), Some(a.as_str())));
    let mut trimmed = false;
    for (q, a) in current.chain(prior) {
        format_turn(&mut text, thinking, q, a)?;
        let rest = &mut buffer[used..];
        let Some(n) = tokenize(&text, rest).filter(|&n| n > 0 && n <= rest.len()) else {
            if used == 0 {
                return Err(Finish::TooLong);
            }
            trimmed = true;
            break;
        };
        if history.is_empty() {
            return Ok((n, false));
        }
        rest[..n].reverse();
        used += n;
    }
    buffer[..used].reverse();
    Ok((used, trimmed))
}

/// Qwen3.5 includes recurrent layers. A partial match cannot be rewound
/// like a pure attention cache. Only continue from the entire live state.
pub fn reusable<T: PartialEq>(prior: &[T], input: &[T], position: usize) -> usize {
    if position == prior.len() && position < input.len() && input.starts_with(prior) {
        position
    } else {
        0
    }
}

/// Incomplete tags and UTF-8 scalars stay private until unambiguous.
#[derive(Default)]
pub struct Visible {
    pending: Vec<u8>,
    hidden: bool,
}

impl Visible {
    pub fn new(thinking: Thinking) -> Self {
        Self {
            hidden: thinking == Thinking::On,
            ..Self::default()
        }
    }

    pub fn push(
        &mut self,
        piece: &[u8],
        emit: impl FnMut(&str) -> Result<(), Finish>,
    ) -> Result<(), Finish> {
        if piece.len() > 4096 {
            return Err(Finish::InvalidText);
        }
        // Borrow ordinary pieces directly. Only a split tag or scalar needs storage.
        if self.pending.is_empty() {
            let tail = Self::filter(piece, &mut self.hidden, emit)?;
            self.pending.extend_from_slice(tail);
        } else {
            self.pending.extend_from_slice(piece);
            let tail = Self::filter(&self.pending, &mut self.hidden, emit)?;
            self.pending.drain(..self.pending.len() - tail.len());
        }
        Ok(())
    }

    fn filter<'a>(
        mut data: &'a [u8],
        hidden: &mut bool,
        mut emit: impl FnMut(&str) -> Result<(), Finish>,
    ) -> Result<&'a [u8], Finish> {
        while !data.is_empty() {
            if let Some(rest) = data.strip_prefix(b"<think>") {
                if *hidden {
                    return Err(Finish::InvalidText);
                }
                *hidden = true;
                data = rest;
            } else if let Some(rest) = data.strip_prefix(b"</think>") {
                if !*hidden {
                    return Err(Finish::InvalidText);
                }
                *hidden = false;
                data = rest;
            } else if data.starts_with(b"<|") {
                return Err(Finish::InvalidText);
            } else if b"<think>".starts_with(data) || b"</think>".starts_with(data) {
                break;
            } else {
                let end = data[1..]
                    .iter()
                    .position(|&c| c == b'<')
                    .map_or(data.len(), |n| n + 1);
                if !*hidden {
                    let bytes = &data[..end];
                    match str::from_utf8(bytes) {
                        Ok(text) => emit(text)?,
                        Err(e) if e.error_len().is_none() && end == data.len() => {
                            let valid = e.valid_up_to();
                            if valid > 0 {
                                emit(
                                    str::from_utf8(&bytes[..valid])
                                        .map_err(|_| Finish::InvalidText)?,
                                )?;
                            }
                            data = &data[valid..];
                            break;
                        }
                        Err(_) => return Err(Finish::InvalidText),
                    }
                }
                data = &data[end..];
            }
        }
        Ok(data)
    }

    pub fn complete(&self) -> bool {
        !self.hidden && self.pending.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use storage::{ModelId::*, artifact};

    #[test]
    fn presets_count_generation_prefix_and_only_keep_complete_pairs() -> Result<(), Finish> {
        for model in [Fast, Search, Medium, Large] {
            let expected =
                "<|im_start|>user\nx<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n";
            let mut buf = vec![0; expected.len()];
            let encode = |s: &str, b: &mut [u8]| {
                b.get_mut(..s.len())?.copy_from_slice(s.as_bytes());
                Some(s.len())
            };
            let mode = artifact(model).thinking;
            assert_eq!(
                prompt(&mut buf, mode, "x", &[], encode)?,
                (expected.len(), false)
            );
            assert_eq!(buf, expected.as_bytes());
            let (_, trimmed) = prompt(&mut buf, mode, "x", &[("q".into(), "a".into())], encode)?;
            assert!(trimmed);
            assert_eq!(buf, expected.as_bytes());
            assert_eq!(
                prompt(&mut buf, mode, "xx", &[], encode),
                Err(Finish::TooLong)
            );
        }
        Ok(())
    }

    #[test]
    fn follow_up_requires_every_live_token() -> Result<(), Finish> {
        let mut prior = String::new();
        format_turn(&mut prior, Thinking::Off, "first", None)?;
        prior.push_str(" hello");
        let mut next = String::new();
        format_turn(&mut next, Thinking::Off, "first", Some(" hello"))?;
        let n = prior.len();
        assert_eq!(reusable(prior.as_bytes(), next.as_bytes(), n), n);
        assert_eq!(reusable(prior.as_bytes(), next.as_bytes(), n - 1), 0);
        assert_eq!(reusable(b"abc", b"abd next", 3), 0);
        assert_eq!(reusable(b"abc", b"abc", 3), 0);
        assert_eq!(reusable(b"abc", b"ab", 3), 0);
        Ok(())
    }

    #[test]
    fn split_hidden_and_utf8() -> Result<(), Finish> {
        let mut out = String::new();
        let mut visible = Visible::new(Thinking::ModelDefault);
        visible.push(b"hello ", |s| {
            out.push_str(s);
            Ok(())
        })?;
        assert_eq!(visible.pending.capacity(), 0);
        for b in "<think>secret</think>🌍".as_bytes() {
            visible.push(&[*b], |s| {
                out.push_str(s);
                Ok(())
            })?;
        }
        assert!(visible.complete());
        assert_eq!(out, "hello 🌍");
        assert_eq!(visible.push(b"<|", |_| Ok(())), Err(Finish::InvalidText));
        Ok(())
    }
}
