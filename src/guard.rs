//! The context guard: restore what the client forgot, then fit the prompt
//! under the ceiling the lane can actually deliver.
//!
//! Why this exists, in one measured sentence: the catalog advertises
//! `contextWindow: 320000` for most ids, and the serving tier delivered a
//! 43,516-token prompt whole while answering 200 on a 43,813-token prompt with
//! the front of it silently discarded. Past the knee the client's system
//! message is gone and nothing reports a failure.
//!
//! Two repairs live here. An honest ceiling the catalog can advertise, so a
//! client compacts early enough; and a server-side transcript, because a
//! stateless lane plus a client that sends only a tail equals amnesia.

use serde::Serialize;

use crate::config::Estimator;
use crate::message::{Content, Message};
use crate::tokens;

#[derive(Debug, Clone)]
pub struct GuardSettings {
    pub context_cap: u32,
    pub output_cap: u32,
    pub estimator: Estimator,
    pub note: String,
}

/// What the guard did, for the response header and the request log.
#[derive(Debug, Clone, Serialize)]
pub struct GuardPlan {
    pub messages: Vec<Message>,
    /// Messages replayed from the stored transcript.
    pub restored: usize,
    /// Messages dropped to fit the ceiling.
    pub trimmed: usize,
    /// Messages whose body was cut because it alone exceeded the ceiling.
    pub truncated: usize,
    /// Estimate for what is actually forwarded, in estimator units.
    pub est_tokens: u32,
    /// Same estimate expressed in provider units via the learned ratio.
    pub est_scaled: u32,
    pub ratio: f64,
    pub cap: u32,
    pub max_tokens: Option<i64>,
    pub disabled: bool,
}

impl GuardPlan {
    /// Compact single-line form, used for `X-Context-Guard`.
    pub fn header(&self) -> String {
        format!(
            "restored={} trimmed={} truncated={} tokens={} ratio={:.2} cap={}",
            self.restored, self.trimmed, self.truncated, self.est_tokens, self.ratio, self.cap
        )
    }
}

/// The ceiling expressed in estimator units.
///
/// `ratio` is actual/estimated from the provider's own count, so an optimistic
/// estimator (ratio > 1) has to shrink the budget it is measured against.
fn cap_units(cap: u32, ratio: f64) -> u32 {
    let ratio = ratio.clamp(0.2, 3.0);
    ((cap as f64) / ratio).round().max(1.0) as u32
}

pub fn plan(
    settings: &GuardSettings,
    incoming: Vec<Message>,
    remembered: Option<&[Message]>,
    ratio: f64,
    max_tokens: Option<i64>,
) -> GuardPlan {
    let ratio = ratio.clamp(0.2, 3.0);

    if settings.context_cap == 0 {
        let est = tokens::estimate_messages(settings.estimator, &incoming);
        return GuardPlan {
            messages: incoming,
            restored: 0,
            trimmed: 0,
            truncated: 0,
            est_tokens: est,
            est_scaled: tokens::scale(est, ratio),
            ratio,
            cap: 0,
            max_tokens,
            disabled: true,
        };
    }

    let (restored_messages, restored) = match remembered {
        Some(previous) if !previous.is_empty() => restore(previous, &incoming),
        _ => (incoming, 0),
    };

    let (messages, trimmed, truncated) = trim(settings, restored_messages, ratio);
    let est = tokens::estimate_messages(settings.estimator, &messages);
    let est_scaled = tokens::scale(est, ratio);
    let max_tokens = clamp_output(settings, est_scaled, max_tokens);

    GuardPlan {
        messages,
        restored,
        trimmed,
        truncated,
        est_tokens: est,
        est_scaled,
        ratio,
        cap: settings.context_cap,
        max_tokens,
        disabled: false,
    }
}

/// Keep every system message plus the newest turns that fit.
///
/// Two invariants the old implementation broke:
///   * the body of an oversized newest message is cut, never forwarded whole
///     (its hard-trim branch was unreachable, so a 200k-token single turn went
///     out against a 40k ceiling);
///   * the kept tail never starts with a `tool` result or with an assistant
///     turn whose tool calls were cut away, since either is a protocol error.
fn trim(settings: &GuardSettings, messages: Vec<Message>, ratio: f64) -> (Vec<Message>, usize, usize) {
    let budget_units = cap_units(settings.context_cap, ratio);
    let estimate = |m: &Message| tokens::estimate_message(settings.estimator, m);

    let (systems, rest): (Vec<Message>, Vec<Message>) =
        messages.into_iter().partition(|m| m.role == "system");
    if rest.is_empty() {
        return (systems, 0, 0);
    }

    let system_tokens: u32 = systems.iter().map(estimate).sum();
    // Everything that rides along but is not a conversation turn has to be
    // reserved here, or the total lands a few tokens over the ceiling. This is
    // exactly how the first version of this function shipped 40,009 tokens
    // against a 40,000 cap: the reply primer and the trim marker were counted
    // nowhere.
    let reserve = tokens::estimate_text(settings.estimator, &settings.note) + tokens::REPLY_PRIMER;
    // Floor at a quarter of the ceiling so a giant system prompt cannot starve
    // the conversation into nothing.
    let budget = budget_units
        .saturating_sub(system_tokens + reserve)
        .max(budget_units / 4);

    let mut total = 0u32;
    let mut start = rest.len();
    while start > 0 {
        let cost = estimate(&rest[start - 1]);
        if total + cost > budget {
            break;
        }
        total += cost;
        start -= 1;
    }

    // The newest message alone is over the ceiling: cut its body instead of
    // sending something the lane will decapitate for us.
    if start == rest.len() {
        let newest = rest.last().cloned().unwrap_or_default();
        let cut = hard_trim(settings, newest, budget);
        let mut out = systems;
        append_note(&mut out, settings);
        out.push(cut);
        return (out, 0, 1);
    }

    // Protocol safety: never begin the kept tail with an orphaned tool result
    // or a tool call whose results were dropped.
    while start < rest.len() {
        let msg = &rest[start];
        if msg.is_tool_result() || (msg.role == "assistant" && msg.has_tool_calls()) {
            start += 1;
        } else {
            break;
        }
    }

    if start >= rest.len() {
        // The walk kept only protocol-glue messages and dropped the actual
        // question; fall back to the newest message, body-trimmed.
        let newest = rest.last().cloned().unwrap_or_default();
        let cut = hard_trim(settings, newest, budget);
        let mut out = systems;
        append_note(&mut out, settings);
        out.push(cut);
        return (out, 0, 1);
    }

    let dropped = start;
    let mut out = systems;
    if dropped > 0 {
        append_note(&mut out, settings);
    }
    out.extend(rest[start..].iter().cloned());
    (out, dropped, 0)
}

fn append_note(out: &mut [Message], settings: &GuardSettings) {
    if let Some(last_system) = out.last_mut() {
        let text = last_system.text();
        let combined = format!("{}\n\n{}", text.trim_end(), settings.note);
        *last_system = last_system.clone().with_text(combined);
    }
}

/// Cut the message body from the front until it fits, keeping the newest text.
///
/// The tail is what a model needs (the actual question), so the survivors are
/// the last characters, not the first ones.
fn hard_trim(settings: &GuardSettings, mut msg: Message, budget: u32) -> Message {
    let text = msg.text();
    if text.is_empty() {
        return msg;
    }
    let chars: Vec<char> = text.chars().collect();
    let overhead = tokens::estimate_message(settings.estimator, &Message::new("user", ""));
    let text_budget = budget.saturating_sub(overhead.min(budget)).max(32);

    let mut low = 1usize;
    let mut high = chars.len();
    let mut best = 1usize;
    while low <= high {
        let mid = low + (high - low) / 2;
        let candidate: String =
            format!("{TRIM_MARKER}{}", chars[chars.len() - mid..].iter().collect::<String>());
        let cost = tokens::estimate_text(settings.estimator, &candidate) + overhead;
        if cost <= text_budget {
            best = mid;
            low = mid + 1;
        } else if mid == 1 {
            break;
        } else {
            high = mid - 1;
        }
    }

    let kept: String = chars[chars.len() - best..].iter().collect();
    let marker = TRIM_MARKER;
    msg.content = Some(Content::Text(format!("{marker}{kept}")));
    msg
}

const TRIM_MARKER: &str = "[earlier part of this message trimmed]\n";

/// Fold a remembered head back in when the client sent only a tail.
pub fn restore(remembered: &[Message], incoming: &[Message]) -> (Vec<Message>, usize) {
    if remembered.is_empty() || incoming.is_empty() {
        return (incoming.to_vec(), 0);
    }
    let known: Vec<String> = remembered.iter().map(Message::fingerprint).collect();
    let first = incoming[0].fingerprint();

    let anchor = match known.iter().position(|f| *f == first) {
        Some(index) => index,
        None => return (incoming.to_vec(), 0),
    };
    if anchor == 0 {
        // The client re-sent everything; nothing to add.
        return (incoming.to_vec(), 0);
    }
    // If the client sent more than one turn, the turn after the anchor has to
    // line up too, or this is a different branch that happens to share a
    // first message (two sessions started from the same prompt).
    if incoming.len() > 1 && remembered.len() > anchor + 1 {
        if remembered[anchor + 1].fingerprint() != incoming[1].fingerprint() {
            return (incoming.to_vec(), 0);
        }
    }

    let mut out = Vec::with_capacity(anchor + incoming.len());
    out.extend(remembered[..anchor].iter().cloned());
    out.extend(incoming.iter().cloned());
    (out, anchor)
}

/// Keep the answer inside the same wall as the prompt.
fn clamp_output(settings: &GuardSettings, est_scaled: u32, max_tokens: Option<i64>) -> Option<i64> {
    let requested = max_tokens?;
    if requested <= 0 {
        return Some(requested);
    }
    if settings.output_cap == 0 {
        return Some(requested);
    }
    let ceiling = settings
        .context_cap
        .saturating_sub(settings.output_cap)
        .max(settings.context_cap / 2) as i64;
    if (est_scaled as i64) + requested > ceiling {
        Some(requested.min(settings.output_cap as i64).max(256))
    } else {
        Some(requested)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DEFAULT_CONTEXT_CAP, DEFAULT_OUTPUT_CAP};

    const FILLER: &str =
        "the quick brown fox jumps over the lazy dog near the river bank ";

    fn settings() -> GuardSettings {
        GuardSettings {
            context_cap: DEFAULT_CONTEXT_CAP,
            output_cap: DEFAULT_OUTPUT_CAP,
            estimator: Estimator::Heuristic,
            note: "[earlier turns trimmed]".into(),
        }
    }

    fn conversation(pairs: usize) -> Vec<Message> {
        let mut out = vec![Message::new("system", "You are a coding agent. Follow the rules.")];
        for i in 0..pairs {
            out.push(Message::new("user", format!("turn {i}: {FILLER}")));
            out.push(Message::new("assistant", format!("done {i}: {FILLER}")));
        }
        out.push(Message::new("user", "FINALQUESTION"));
        out
    }

    #[test]
    fn small_prompt_is_untouched() {
        let incoming = vec![
            Message::new("system", "be terse"),
            Message::new("user", "hi"),
            Message::new("assistant", "hello"),
            Message::new("user", "build it"),
        ];
        let plan = plan(&settings(), incoming.clone(), None, 1.0, Some(100));
        assert_eq!(plan.trimmed, 0);
        assert_eq!(plan.truncated, 0);
        assert_eq!(plan.messages.len(), incoming.len());
        assert_eq!(plan.max_tokens, Some(100));
    }

    #[test]
    fn oversized_conversation_keeps_system_and_newest_turn() {
        let plan = plan(&settings(), conversation(3_000), None, 1.0, Some(4096));
        assert!(plan.trimmed > 0);
        assert_eq!(plan.messages[0].role, "system");
        assert!(plan.messages[0].text().contains("You are a coding agent"));
        assert!(plan.messages[0].text().contains("[earlier turns trimmed]"));
        assert_eq!(plan.messages.last().unwrap().text(), "FINALQUESTION");
        assert!(plan.est_scaled <= plan.cap);
    }

    #[test]
    fn a_single_enormous_message_is_cut_instead_of_forwarded_whole() {
        // This is the regression the Python guard had: its hard-trim branch was
        // unreachable, so one 200k-token turn went out against a 40k ceiling.
        let big = "x".repeat(600_000);
        let incoming = vec![
            Message::new("system", "be terse"),
            Message::new("user", big),
        ];
        let plan = plan(&settings(), incoming, None, 1.0, Some(256));
        assert_eq!(plan.truncated, 1);
        assert_eq!(plan.messages.len(), 2);
        assert!(
            plan.est_scaled <= plan.cap,
            "forwarded {} estimated tokens against a {} cap",
            plan.est_scaled,
            plan.cap
        );
        assert!(plan.messages[1].text().contains("trimmed"));
    }

    #[test]
    fn the_newest_text_survives_a_body_cut() {
        let mut big = "x".repeat(400_000);
        big.push_str(" THE ACTUAL QUESTION");
        let incoming = vec![Message::new("user", big)];
        let plan = plan(&settings(), incoming, None, 1.0, None);
        assert!(plan.messages[0].text().ends_with("THE ACTUAL QUESTION"));
    }

    #[test]
    fn a_tail_only_follow_up_gets_its_head_back() {
        let first = vec![
            Message::new("system", "You are a coding agent."),
            Message::new("user", "my project is a rust webserver"),
            Message::new("assistant", "understood"),
            Message::new("user", "add a health endpoint"),
            Message::new("assistant", "added"),
        ];
        let tail = vec![
            Message::new("user", "add a health endpoint"),
            Message::new("assistant", "added"),
            Message::new("user", "now add metrics"),
        ];
        let (restored, anchor) = restore(&first, &tail);
        assert_eq!(anchor, 3);
        assert_eq!(restored.len(), 6);
        assert_eq!(restored[0].role, "system");
        assert!(restored[1].text().contains("rust webserver"));
        assert_eq!(restored.last().unwrap().text(), "now add metrics");
    }

    #[test]
    fn a_different_branch_sharing_the_first_turn_is_not_merged() {
        let first = vec![
            Message::new("user", "add a health endpoint"),
            Message::new("assistant", "added"),
            Message::new("user", "now add metrics"),
        ];
        let other = vec![
            Message::new("user", "add a health endpoint"),
            Message::new("assistant", "I would rather not"),
            Message::new("user", "explain why"),
        ];
        let (restored, anchor) = restore(&first, &other);
        assert_eq!(anchor, 0);
        assert_eq!(restored.len(), other.len());
    }

    #[test]
    fn a_cut_never_strands_a_tool_result() {
        let mut messages = vec![Message::new("system", "agent")];
        for i in 0..1_500 {
            messages.push(Message::new("user", format!("step {i} {FILLER}")));
            let mut assistant = Message::new("assistant", "");
            assistant.tool_calls = Some(vec![serde_json::json!({
                "id": format!("c{i}"),
                "type": "function",
                "function": {"name": "read", "arguments": "{}"}
            })]);
            messages.push(assistant);
            let mut tool = Message::new("tool", FILLER.repeat(4));
            tool.tool_call_id = Some(format!("c{i}"));
            messages.push(tool);
        }
        messages.push(Message::new("user", "LAST"));

        let plan = plan(&settings(), messages, None, 1.0, None);
        assert!(plan.trimmed > 0);
        let first_non_system = plan
            .messages
            .iter()
            .find(|m| m.role != "system")
            .expect("a kept turn");
        assert_ne!(first_non_system.role, "tool");
        assert!(!(first_non_system.role == "assistant" && first_non_system.has_tool_calls()));
        assert_eq!(plan.messages.last().unwrap().text(), "LAST");
    }

    #[test]
    fn a_pessimistic_estimate_trims_more_than_a_corrected_one() {
        let incoming = conversation(3_000);
        let pessimistic = plan(&settings(), incoming.clone(), None, 1.6, None);
        let corrected = plan(&settings(), incoming, None, 0.8, None);
        assert!(
            corrected.trimmed <= pessimistic.trimmed,
            "corrected ratio kept {} vs pessimistic {}",
            corrected.trimmed,
            pessimistic.trimmed
        );
        assert!(corrected.est_tokens > pessimistic.est_tokens);
    }

    #[test]
    fn max_tokens_is_clamped_when_the_prompt_is_large() {
        let plan = plan(&settings(), conversation(3_000), None, 1.0, Some(131_072));
        assert_eq!(plan.max_tokens, Some(DEFAULT_OUTPUT_CAP as i64));
    }

    #[test]
    fn zero_cap_disables_the_guard_entirely() {
        let mut settings = settings();
        settings.context_cap = 0;
        let incoming = conversation(2_000);
        let count = incoming.len();
        let plan = plan(&settings, incoming, None, 1.0, None);
        assert!(plan.disabled);
        assert_eq!(plan.messages.len(), count);
        assert_eq!(plan.trimmed, 0);
    }
}
