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
    if let Some(answer) = answer {
        buf.push_str(normalize(answer, thinking));
        buf.push_str(END);
    } else {
        buf.push_str(match thinking {
            Thinking::Off => "<think>\n\n</think>\n\n",
            Thinking::On => "<think>\n",
            Thinking::ModelDefault => "",
        });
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
        rest[..n].reverse();
        used += n;
    }
    buffer[..used].reverse();
    Ok((used, trimmed))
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
        mut emit: impl FnMut(&str) -> Result<(), Finish>,
    ) -> Result<(), Finish> {
        if piece.len() > 4096 {
            return Err(Finish::InvalidText);
        }
        self.pending.extend_from_slice(piece);
        let mut data = &self.pending[..];
        while !data.is_empty() {
            if let Some(rest) = data.strip_prefix(b"<think>") {
                if self.hidden {
                    return Err(Finish::InvalidText);
                }
                self.hidden = true;
                data = rest;
            } else if let Some(rest) = data.strip_prefix(b"</think>") {
                if !self.hidden {
                    return Err(Finish::InvalidText);
                }
                self.hidden = false;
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
                if !self.hidden {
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
        self.pending.drain(..self.pending.len() - data.len());
        Ok(())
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
        for (model, suffix) in [
            (Fast, "<think>\n\n</think>\n\n"),
            (Medium, "<think>\n\n</think>\n\n"),
            (Search, ""),
            (Large, "<think>\n\n</think>\n\n"),
        ] {
            let expected =
                format!("<|im_start|>user\nx<|im_end|>\n<|im_start|>assistant\n{suffix}");
            let mut buf = vec![0; expected.len()];
            let encode = |s: &str, b: &mut [u8]| {
                b.get_mut(..s.len())?.copy_from_slice(s.as_bytes());
                Some(s.len())
            };
            let mode = artifact(model).thinking;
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
    fn split_hidden_and_utf8() -> Result<(), Finish> {
        let mut out = String::new();
        let mut visible = Visible::new(Thinking::ModelDefault);
        for b in "<think>secret</think>🌍".as_bytes() {
            visible.push(&[*b], |s| {
                out.push_str(s);
                Ok(())
            })?;
        }
        assert!(visible.complete());
        assert_eq!(out, "🌍");
        Ok(())
    }
}
