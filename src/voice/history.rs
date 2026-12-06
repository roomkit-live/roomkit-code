//! Present concurrent speech after the coding response that was generated without it.
use roomkit::model::{EventDirection, EventType, RoomEvent};

pub(crate) const READ_THROUGH: &str = "roomkit_code_read_through";

fn passive_voice(row: &RoomEvent) -> bool {
    if row.r#type != EventType::Message || row.source.direction != EventDirection::Inbound {
        return false;
    }
    if super::transcript::speech_provider(row).is_some() {
        return true;
    }
    row.source.channel_id.as_str() == crate::names::TERMINAL
        && row.addressed_to.as_deref() == Some(&[])
        && super::turns::recorded_operation(row, row.room_id.as_str())
            .is_some_and(|operation| operation.starts_with("voice-heard-"))
}

/// Only this model's copy gets a replay position. The stored event, timeline and
/// timestamps keep their original order. A later turn can therefore reuse the
/// exact request and answer, then read everything said while the model was busy.
pub(crate) fn after_coding_replies(rows: &mut [RoomEvent], agent: &str) {
    if !rows.iter().any(passive_voice) {
        return;
    }
    let mut windows = std::collections::BTreeMap::<u64, u64>::new();
    for row in rows.iter() {
        if row.source.channel_id.as_str() == agent
            && row.source.direction == EventDirection::Outbound
            && let Some(start) = row.metadata.get(READ_THROUGH).and_then(|v| v.as_u64())
            && start < row.index
        {
            let end = windows.entry(start).or_insert(row.index);
            *end = (*end).max(row.index);
        }
    }
    if windows.is_empty() {
        return;
    }
    // The transcript interleaves private tool and instruction rows by index.
    // Give a deferred caption the closing reply's position. A stable sort
    // places that reply first and keeps its captions in the order they arrived.
    let mut moved = false;
    for row in rows.iter_mut() {
        if passive_voice(row)
            && let Some((_, &end)) = windows.range(..row.index).next_back()
            && row.index < end
        {
            row.index = end;
            moved = true;
        }
    }
    if moved {
        rows.sort_by_cached_key(|row| (row.index, passive_voice(row)));
    }
}
