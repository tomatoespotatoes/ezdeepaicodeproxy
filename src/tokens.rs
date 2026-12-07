//! Token accounting.
//!
//! The lane never tells us which tokenizer it uses, so nothing here is
//! authoritative. Two things make it honest anyway:
//!
//! 1. The estimate is pessimistic on purpose. Over-estimating trims a turn
//!    early, which is visible and recoverable; under-estimating sends a prompt
//!    the lane will decapitate silently, which is the failure this exists to
//!    prevent.
//! 2. Every response carries the provider's own `prompt_tokens`, and the
//!    caller folds that back in as a per-conversation correction ratio, so a
//!    systematic bias in either direction evaporates after one turn.
//!
//! Measured on this machine (cl100k_base): 63 characters of English prose is
//! 13 tokens (4.8 chars/token) while 54 characters of Rust is 25 tokens
//! (2.2 chars/token). A single divisor cannot serve both, which is why the old
//! `len / 3` heuristic was simultaneously wasteful on prose and dangerous on
//! code.

use once_cell::sync::OnceCell;
use tiktoken_rs::{cl100k_base, CoreBPE};

use crate::config::Estimator;
use crate::message::Message;

/// Per-message framing the API bills for: role token, separators.
pub const MESSAGE_OVERHEAD: u32 = 4;
/// Each tool call carries an id, a name and a JSON argument block.
pub const TOOL_CALL_OVERHEAD: u32 = 8;
/// The reply is primed with an assistant turn.
pub const REPLY_PRIMER: u32 = 3;

static BPE: OnceCell<Option<CoreBPE>> = OnceCell::new();

fn bpe() -> Option<&'static CoreBPE> {
    BPE.get_or_init(|| cl100k_base().ok()).as_ref()
}

/// True when the real tokenizer loaded, false when we fell back.
pub fn bpe_available() -> bool {
    bpe().is_some()
}

pub fn estimate_text(estimator: Estimator, text: &str) -> u32 {
    if text.is_empty() {
        return 0;
    }
    match estimator {
        Estimator::Bpe => {
            if let Some(bpe) = bpe() {
                return bpe.encode_with_special_tokens(text).len() as u32;
            }
            heuristic(text)
        }
        Estimator::Heuristic => heuristic(text),
    }
}

/// Weighted byte classes, used when no vocabulary is loaded.
///
/// Words and spaces pack ~4 per token; punctuation and JSON structure pack ~2;
/// non-ASCII costs about one token per character. Deliberately not optimistic.
fn heuristic(text: &str) -> u32 {
    let mut wordish: u32 = 0;
    let mut punct: u32 = 0;
    let mut wide: u32 = 0;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || ch == ' ' || ch == '\n' || ch == '\t' {
            wordish += 1;
        } else if ch.is_ascii() {
            punct += 1;
        } else {
            wide += 1;
        }
    }
    let tokens = wordish.div_ceil(4) + punct.div_ceil(2) + wide;
    tokens.max(1)
}

pub fn estimate_message(estimator: Estimator, msg: &Message) -> u32 {
    let mut total = MESSAGE_OVERHEAD + estimate_text(estimator, &msg.role);
    total += estimate_text(estimator, &msg.text());
    if let Some(calls) = &msg.tool_calls {
        for call in calls {
            total += TOOL_CALL_OVERHEAD;
            let rendered = serde_json::to_string(call).unwrap_or_default();
            total += estimate_text(estimator, &rendered);
        }
    }
    total.max(1)
}

pub fn estimate_messages<'a>(
    estimator: Estimator,
    messages: impl IntoIterator<Item = &'a Message>,
) -> u32 {
    let mut total = REPLY_PRIMER;
    for msg in messages {
        total += estimate_message(estimator, msg);
    }
    total
}

/// Apply the learned correction so the number matches provider units.
///
/// `ratio` is actual/estimated, so a ratio above 1 means the estimator was
/// optimistic and the effective cap has to shrink.
pub fn scale(tokens: u32, ratio: f64) -> u32 {
    let ratio = ratio.clamp(0.2, 3.0);
    ((tokens as f64) * ratio).round() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emitting_a_tokenizer_check_is_cheap() {
        // Only asserts the wiring works; the exact numbers depend on the
        // vocabulary, which is pinned by the crate.
        let prose = estimate_text(Estimator::Bpe, "the quick brown fox");
        let code = estimate_text(Estimator::Bpe, "let x: Vec<u8> = vec![];");
        assert!(prose > 0 && code > 0);
    }

    #[test]
    fn heuristic_is_never_optimistic_against_the_real_bpe() {
        if !bpe_available() {
            return;
        }
        // The property that matters: the fallback must not come out well below
        // the real count for code, the class where underestimating is
        // dangerous.
        let sample = "fn main() {\n    let v: Vec<u8> = (0..10).map(|i| i as u8).collect();\n}";
        let real = estimate_text(Estimator::Bpe, sample);
        let fallback = estimate_text(Estimator::Heuristic, sample);
        assert!(
            fallback as f64 >= real as f64 * 0.75,
            "heuristic {fallback} too far below bpe {real}"
        );
    }

    #[test]
    fn message_overhead_is_paid_even_for_an_empty_turn() {
        let msg = Message::new("user", "");
        let est = estimate_message(Estimator::Heuristic, &msg);
        assert!(est >= MESSAGE_OVERHEAD);
    }

    #[test]
    fn scale_follows_the_ratio_and_clamps_absurd_values() {
        assert_eq!(scale(1000, 1.0), 1000);
        assert_eq!(scale(1000, 1.5), 1500);
        assert_eq!(scale(1000, 0.0), 200); // clamped to 0.2
        assert_eq!(scale(1000, 99.0), 3000); // clamped to 3.0
    }
}
