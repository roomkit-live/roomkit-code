//! Validate correspondence at the executor owner.
use roomkit::model::Metadata;
pub(crate) use roomkit_tools_coding_agent::{ANSWER_PEER, ASK_PEER, peers::PeerTool};
use serde::Deserialize;
use serde_json::Value;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Question {
    pub task_id: String,
    pub question: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Answer {
    pub question_id: String,
    pub answer: String,
}

pub(super) enum Message {
    Question(Question),
    Answer(Answer),
}

impl Message {
    pub(super) fn parse(tool: PeerTool, args: Metadata) -> Result<Self, String> {
        let args = Value::Object(args);
        let message = match tool {
            PeerTool::Ask => serde_json::from_value(args).map(Self::Question),
            PeerTool::Answer => serde_json::from_value(args).map(Self::Answer),
        }
        .map_err(|e| e.to_string())?;
        let (id, text) = match &message {
            Self::Question(q) => (&q.task_id, &q.question),
            Self::Answer(a) => (&a.question_id, &a.answer),
        };
        super::super::identifier(id)?;
        if text.trim().is_empty()
            || text.chars().count() > 2000
            || text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        {
            return Err("Use 1–2000 characters of text for a consultation".into());
        }
        Ok(message)
    }
}
