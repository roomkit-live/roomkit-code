//! Fit recalled material into one allowance shared by an index and explicit lookups.
use roomkit_ai::{
    AiContentPart, AiContext, AiMessage, AiMessageContent, AiRole, Tool,
    memory::{estimate_context_tokens, estimate_message_tokens, estimate_tokens},
};
use roomkit_tools_memory::{MemoryInput, MemoryTool};
use std::{borrow::Cow, collections::HashSet, time::Duration};
use tokio_util::sync::CancellationToken;

pub(super) type TitleCache = std::sync::Arc<tokio::sync::Mutex<Option<(String, Vec<String>)>>>;

#[derive(Clone)]
pub(crate) struct View {
    store: MemoryTool,
    titles_by_turn: TitleCache,
    window: Option<usize>,
    output: usize,
    allowance: usize,
}
impl View {
    pub fn new(store: MemoryTool, window: Option<u64>, output: Option<u32>) -> Self {
        let window = window.and_then(|v| usize::try_from(v).ok());
        Self {
            store,
            titles_by_turn: Default::default(),
            window,
            output: output.unwrap_or_default() as usize,
            allowance: window.map_or(256, |w| (w / 32).min(1024)),
        }
    }

    pub fn tool(&self, history: Option<super::History>) -> impl Tool {
        super::tool::RecallTool {
            history,
            titles_by_turn: self.titles_by_turn.clone(),
            inner: roomkit_tools_roomkit::Memory::new(self.store.clone()),
            allowance: self.allowance,
        }
    }

    async fn titles(&self) -> Vec<String> {
        let input = MemoryInput {
            action: "search".into(),
            ..Default::default()
        };
        let token = CancellationToken::new();
        let _cancel = token.clone().drop_guard();
        let result =
            tokio::time::timeout(Duration::from_secs(1), self.store.call(input, &token)).await;
        match result {
            Ok(Ok(output)) => output
                .data
                .notes
                .into_iter()
                .map(|n| format!("{} — {}", n.id, n.title))
                .collect(),
            // An unavailable index must not block a conversation. An explicit call
            // still explains the backend error to the user.
            _ => Vec::new(),
        }
    }

    pub(super) async fn prepare<'a>(&self, context: &'a AiContext) -> Cow<'a, AiContext> {
        let titles = if let Some(turn) = roomkit::current_turn_id() {
            let mut cached = self.titles_by_turn.lock().await;
            if cached.as_ref().is_none_or(|(id, _)| id != &turn) {
                *cached = Some((turn, self.titles().await));
            }
            cached
                .as_ref()
                .map(|(_, titles)| titles.clone())
                .unwrap_or_default()
        } else {
            self.titles().await
        };
        if titles.is_empty() && !context.messages.iter().any(has_memory_result) {
            return Cow::Borrowed(context);
        }
        Cow::Owned(self.project(context.clone(), &titles))
    }

    fn project(&self, mut context: AiContext, titles: &[String]) -> AiContext {
        let results = take_results(&mut context);
        let mut remaining = self.allowance;
        if let Some(window) = self.window {
            let reserved = context.max_tokens.map_or(self.output, |v| v as usize);
            remaining = remaining.min(
                window
                    .saturating_sub(estimate_context_tokens(&context))
                    .saturating_sub(reserved),
            );
        }
        let mut seen = HashSet::new();
        for (i, j, text, note) in results.into_iter().rev() {
            if remaining == 0 || !seen.insert(text.clone()) {
                continue;
            }
            let shown = if note {
                note_excerpt(&text, remaining)
            } else {
                excerpt(&text, remaining)
            };
            if shown.is_empty() {
                continue;
            }
            remaining = remaining.saturating_sub(estimate_tokens(&shown));
            if let AiMessageContent::Parts(parts) = &mut context.messages[i].content
                && let AiContentPart::ToolResult(t) = &mut parts[j]
            {
                t.result = shown.into();
            }
        }
        if let Some(index) = index_message(titles, remaining) {
            append_index(&mut context, index);
        }
        context
    }
}

/// Keep the user's request and its tool calls and results in their original order.
fn append_index(context: &mut AiContext, index: AiMessage) {
    let request = context.messages.iter_mut().rev().find(|message| {
        message.role == AiRole::User
            && !matches!(
                &message.content, AiMessageContent::Parts(parts)
                    if parts.iter().any(|part| matches!(part, AiContentPart::ToolResult(_)))
            )
    });
    if let Some(user) = request {
        let block = format!("\n\n{}", index.text());
        match &mut user.content {
            AiMessageContent::Text(text) => text.push_str(&block),
            AiMessageContent::Parts(parts) => {
                parts.push(AiContentPart::Text(roomkit_ai::AiTextPart::new(block)));
            }
        }
    } else if context.messages.is_empty() {
        context.messages.push(index);
    }
}

/// The memory results of `context`, taken out of it, oldest first: where
/// each stands, its text, and whether it reads a note, which is then
/// fitted as one ([`note_excerpt`]).
fn take_results(context: &mut AiContext) -> Vec<(usize, usize, String, bool)> {
    let reads = note_reads(context);
    let mut results = Vec::new();
    for (i, message) in context.messages.iter_mut().enumerate() {
        let AiMessageContent::Parts(parts) = &mut message.content else {
            continue;
        };
        for (j, part) in parts.iter_mut().enumerate() {
            if let AiContentPart::ToolResult(t) = part
                && t.name == "memory"
                && !t.is_error
            {
                let text = t.as_text();
                let note = reads.contains(&t.tool_call_id) || cut(&text).is_some();
                t.result = "…".into();
                results.push((i, j, text, note));
            }
        }
    }
    results
}

/// The calls of `context` that read a note by its ID.
fn note_reads(context: &AiContext) -> HashSet<String> {
    let reads_a_note = |part: &AiContentPart| match part {
        AiContentPart::ToolCall(call) if call.name == "memory" => {
            let given = |key: &str| call.arguments.get(key).filter(|value| !value.is_null());
            let read = given("action").and_then(|action| action.as_str()) == Some("read");
            (read && given("reference").is_none()).then(|| call.id.clone())
        }
        _ => None,
    };
    let parts = context
        .messages
        .iter()
        .filter_map(|message| match &message.content {
            AiMessageContent::Parts(parts) => Some(parts),
            _ => None,
        });
    parts.flatten().filter_map(reads_a_note).collect()
}

fn has_memory_result(message: &AiMessage) -> bool {
    let AiMessageContent::Parts(parts) = &message.content else {
        return false;
    };
    parts.iter().any(|part| matches!(part, AiContentPart::ToolResult(result) if result.name == "memory" && !result.is_error))
}

fn index_message(titles: &[String], budget: usize) -> Option<AiMessage> {
    use roomkit_core::rules::transcript::without_tags;
    const TAG: &str = "project_memory_index";
    let mut block = format!("<{TAG}>\n");
    let closing = format!("</{TAG}>");
    let envelope = AiMessage::new(AiRole::User, format!("{block}{closing}"));
    // Charge the envelope first. Each complete line costs at least its RoomKit
    // estimate; any discarded rounding space stays free for the conversation.
    let mut space = budget.saturating_sub(estimate_message_tokens(&envelope));
    let mut added = false;
    for title in titles {
        let line = without_tags(TAG, title);
        let cost = estimate_tokens(&line) + 1;
        if cost > space {
            break;
        }
        block.push_str(&line);
        block.push('\n');
        space -= cost;
        added = true;
    }
    block.push_str(&closing);
    added.then(|| AiMessage::new(AiRole::User, block))
}

/// RoomKit estimates one token per four code points, plus one.
pub(super) fn excerpt(text: &str, budget: usize) -> String {
    clip_chars(text, budget.saturating_mul(4).saturating_sub(1))
}

/// What a note's excerpt ends with, around the count of the characters it
/// leaves out.
const CUT_OPEN: &str = "…\n[This note is cut here: ";
const CUT_CLOSE: &str = " more characters are not shown. Saving this text back would lose them.]";

/// What `text` shows of a note and how many characters it leaves out, when
/// it is a note's excerpt.
fn cut(text: &str) -> Option<(&str, usize)> {
    let (shown, counted) = text.rsplit_once(CUT_OPEN)?;
    let count = counted.strip_suffix(CUT_CLOSE)?;
    if count.starts_with('0') || !count.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let left_out = count.parse().ok()?;
    Some((shown, left_out))
}

/// A note read by its ID, within `budget` tokens. One that does not fit
/// ends by saying how much it leaves out: a save replaces the note with the
/// text it is given, and an agent saving back what it read would cut the
/// note there. An excerpt fitted again counts what both cuts leave out, and
/// a budget too small to say so shows nothing of the note.
pub(super) fn note_excerpt(text: &str, budget: usize) -> String {
    let limit = budget.saturating_mul(4).saturating_sub(1);
    if text.char_indices().nth(limit).is_none() {
        return text.into();
    }
    let (shown, already) = cut(text).unwrap_or((text, 0));
    let visible = shown.chars().count();
    let whole = visible.saturating_add(already);
    let notice = |left_out: usize| format!("{CUT_OPEN}{left_out}{CUT_CLOSE}");
    // The count it states is at most as long as the whole's.
    let room = limit
        .saturating_sub(notice(whole).chars().count())
        .min(visible);
    if room == 0 {
        return String::new();
    }
    let mut kept: String = shown.chars().take(room).collect();
    kept.push_str(&notice(whole - room));
    kept
}

pub(super) fn clip_chars(text: &str, limit: usize) -> String {
    if limit == 0 {
        return String::new();
    }
    if text.char_indices().nth(limit).is_none() {
        return text.into();
    }
    let mut kept: String = text.chars().take(limit.saturating_sub(1)).collect();
    kept.push('…');
    kept
}
