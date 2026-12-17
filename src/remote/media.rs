//! Worker-local PNGs. Ordinary message attachments stay in their own room.
//! Explicitly staged task inputs have a separate store scoped to the parent
//! conversation in this workspace. Redis transports only the reference.
use crate::images::Images;
use roomkit::{
    AttachedMedia, MediaResolver,
    model::{ChannelId, MediaContent, RoomEvent, RoomId},
};
use std::sync::Arc;

const FIELD: &str = "executor_attachments";
const PREFIX: &str = "worker-png://";

pub(super) fn validate(references: &[String]) -> Result<(), String> {
    if references.len() > roomkit_tui::protocol::MAX_IMAGES {
        return Err("Use up to four worker PNG references".into());
    }
    for (index, reference) in references.iter().enumerate() {
        if digest(reference).is_none() || references[..index].contains(reference) {
            return Err(
                "Use distinct worker-png:// references with lowercase SHA-256 digests".into(),
            );
        }
    }
    Ok(())
}

fn digest(reference: &str) -> Option<&str> {
    reference.strip_prefix(PREFIX).filter(|hash| {
        hash.len() == 64
            && hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

pub(super) fn attach(event: &mut RoomEvent, references: &[String]) {
    if !references.is_empty() && event.source.channel_id == ChannelId::system() {
        event
            .metadata
            .insert(FIELD.into(), serde_json::json!(references));
    }
}

pub(super) fn reader() -> AttachedMedia {
    AttachedMedia::new(|event| {
        if event.source.channel_id != ChannelId::system() {
            return Ok(Vec::new());
        }
        let Some(value) = event.metadata.get(FIELD) else {
            return Ok(Vec::new());
        };
        let references: Vec<String> =
            serde_json::from_value(value.clone()).map_err(|_| "Invalid worker attachment list")?;
        validate(&references)?;
        references
            .into_iter()
            .map(|url| {
                MediaContent::new(url, "image/png").map_err(|_| "Invalid worker attachment".into())
            })
            .collect()
    })
}

fn parent(room: &RoomId) -> Option<RoomId> {
    let (owner, id) = room.as_str().rsplit_once("::task-")?;
    (id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| RoomId::new(owner).ok())
        .flatten()
}

pub(super) fn resolver(messages: Arc<Images>, staged: Arc<Images>) -> MediaResolver {
    MediaResolver::new(move |media, room| {
        let messages = messages.clone();
        let staged = staged.clone();
        async move {
            if media.mime_type != "image/png" {
                return Ok(None);
            }
            Ok(tokio::task::spawn_blocking(move || {
                if let Some(hash) = digest(&media.url) {
                    staged.read_png(&parent(&room)?, &format!("attachment://{hash}"))
                } else {
                    messages.read_png(&room, &media.url)
                }
            })
            .await
            .ok()
            .flatten())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use roomkit::model::{ChannelType, EventSource, TextContent};

    #[tokio::test]
    async fn staged_png_is_scoped_to_the_worker_and_the_parent_and_rechecked() -> crate::Result<()>
    {
        let temp = tempfile::tempdir()?;
        let first = Images::new(temp.path().join("one"));
        let second = Images::new(temp.path().join("two"));
        let owner = RoomId::new("main")?;
        let room = RoomId::new("main::task-abcdef987654")?;
        let source = EventSource::new(ChannelId::system(), ChannelType::SYSTEM);
        let mut event = RoomEvent::new(room.clone(), source, TextContent::new("request"));
        let image = crate::images::tests::fixture()?;
        let content = first.prepare(&owner, "", &[image]).await?;
        let roomkit::model::EventContent::Composite(parts) = content else {
            return Err("Expected image".into());
        };
        let roomkit::model::EventContent::Media(item) = &parts.parts()[0] else {
            return Err("Expected PNG".into());
        };
        let reference = item.url.replace("attachment://", PREFIX);
        attach(&mut event, std::slice::from_ref(&reference));
        let png = reader().call(&event)?.remove(0);
        let worker = resolver(second.clone(), first);
        let other = resolver(second.clone(), second);
        assert!(other.call(png.clone(), room.clone()).await?.is_none());
        assert!(
            worker
                .call(png.clone(), RoomId::new("other::task-abcdef987654")?)
                .await?
                .is_none()
        );
        assert!(worker.call(png.clone(), room.clone()).await?.is_some());
        temp.close()?;
        assert!(worker.call(png, room).await?.is_none());
        assert!(validate(&[reference.clone(), reference]).is_err());
        assert!(validate(&["file:///etc/passwd".into()]).is_err());
        Ok(())
    }
}
