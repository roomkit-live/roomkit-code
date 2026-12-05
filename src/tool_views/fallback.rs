//! Pending calls and historical results whose schema is unknown.
use std::fmt::{self, Write};

use roomkit_tui::{
    content,
    protocol::ToolCall,
    render::{Line, Span, Tone},
};
use serde_json::Value;

pub(super) fn render(call: &ToolCall) -> Vec<Line> {
    let args = json(&call.arguments, 8_192);
    let mut lines = vec![vec![Span::new(format!("args: {args}"), Tone::Muted)]];
    if !call.text.is_empty() {
        lines.extend(content::json_or_plain(&call.text));
    } else if let Some(data) = &call.data {
        lines.extend(content::json_or_plain(&json(data, 65_536)));
    }
    lines
}

pub(super) fn json(value: &Value, limit: usize) -> String {
    // Stop the serializer as soon as its text cannot fit the renderer.
    struct Prefix {
        text: String,
        limit: usize,
    }
    impl Write for Prefix {
        fn write_str(&mut self, part: &str) -> fmt::Result {
            let left = self.limit - self.text.len();
            if part.len() <= left {
                self.text.push_str(part);
                Ok(())
            } else {
                self.text.push_str(&part[..part.floor_char_boundary(left)]);
                Err(fmt::Error)
            }
        }
    }
    let mut prefix = Prefix {
        text: String::new(),
        limit,
    };
    if write!(prefix, "{value}").is_err() {
        prefix
            .text
            .truncate(prefix.text.floor_char_boundary(limit - '…'.len_utf8()));
        prefix.text.push('…');
    }
    prefix.text
}
