//! Rank candidate messages with the store's full-text search. Audit events
//! can also match its index, so widen the candidate page before giving up.
use super::*;
use roomkit_providers_sqlite::SearchEventsOptions;
use std::collections::{HashMap, hash_map::Entry};

const RESULTS: usize = 4;
const MAX_CANDIDATES: usize = 512;

impl History {
    pub(super) async fn search(
        &self,
        room: &Room,
        query: &str,
        allowance: usize,
    ) -> Result<String, ToolError> {
        let mut rooms = HashMap::new();
        let matches = self.matches(room, query, &mut rooms).await?;
        if !matches.is_empty() {
            return Ok(excerpts(&matches, query, allowance));
        }
        // Natural-language queries often add a generic word absent from the exchange.
        // Keep at least two words and tell the reader which subset matched.
        let terms: Vec<_> = query.split_whitespace().collect();
        if (3..=5).contains(&terms.len()) {
            for omit in (0..terms.len()).rev() {
                let words: Vec<_> = terms
                    .iter()
                    .enumerate()
                    .filter_map(|(i, t)| (i != omit).then_some(*t))
                    .collect();
                let subset = words.join(" ");
                let matches = self.matches(room, &subset, &mut rooms).await?;
                if !matches.is_empty() {
                    let label = format!("Partial match ({subset})\n");
                    let body = excerpts(
                        &matches,
                        &subset,
                        allowance.saturating_sub(label.chars().count().div_ceil(4)),
                    );
                    return Ok(if body.is_empty() {
                        excerpts(&matches, &subset, allowance)
                    } else {
                        label + &body
                    });
                }
            }
        }
        Ok("No matching visible conversation messages in the bounded search. Try a more distinctive topic word.".into())
    }

    async fn matches(
        &self,
        caller: &Room,
        query: &str,
        rooms: &mut HashMap<RoomId, Option<RoomContext>>,
    ) -> Result<Vec<Message>, ToolError> {
        let mut limit = 32;
        loop {
            let candidates = self
                .store
                .search_events(
                    query,
                    SearchEventsOptions {
                        room_id: None,
                        limit: limit as u64,
                    },
                )
                .await
                .map_err(|e| ToolError::raised(&e))?;
            let full = candidates.len() == limit;
            let mut matches = Vec::new();
            for event in candidates {
                if event.r#type != EventType::Message || event.room_id == caller.id {
                    continue;
                }
                let context = match rooms.entry(event.room_id.clone()) {
                    Entry::Vacant(entry) => {
                        let context = self.readable(entry.key(), caller).await?;
                        entry.insert(context)
                    }
                    Entry::Occupied(entry) => entry.into_mut(),
                };
                if let Some(context) = context {
                    matches.extend(self.messages(context, vec![event]));
                }
                if matches.len() == RESULTS {
                    break;
                }
            }
            if matches.len() == RESULTS || !full || limit == MAX_CANDIDATES {
                return Ok(matches);
            }
            limit *= 4;
        }
    }
}

fn excerpts(messages: &[Message], query: &str, allowance: usize) -> String {
    let Some(first) = messages.first() else {
        return String::new();
    };
    let budget = allowance.saturating_mul(4).saturating_sub(1);
    let footer = format!(
        "Read the surrounding exchange with action read and reference {}.",
        first.reference
    );
    if footer.chars().count() > budget {
        return if first.reference.chars().count() <= budget {
            first.reference.clone()
        } else {
            String::new()
        };
    }
    let mut remaining = budget - footer.chars().count();
    let terms: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut lines = Vec::new();
    for (index, message) in messages.iter().enumerate() {
        let overhead = message.line("").chars().count() + 1;
        if remaining <= overhead {
            break;
        }
        let room = (remaining / (messages.len() - index))
            .saturating_sub(overhead)
            .min(220);
        let mut offset = 0;
        let found = message
            .text
            .split_whitespace()
            .find_map(|word| {
                let at = offset + message.text[offset..].find(word)?;
                offset = at + word.len();
                let lower = word.to_lowercase();
                terms.iter().any(|term| lower.contains(term)).then_some(at)
            })
            .unwrap_or(0);
        let start = message.text[..found]
            .char_indices()
            .rev()
            .nth(36)
            .map_or(0, |(i, _)| i);
        let snippet = super::super::view::clip_chars(&message.text[start..], room);
        remaining -= overhead + snippet.chars().count();
        lines.push(message.line(&snippet));
    }
    lines.push(footer);
    lines.join("\n")
}
