//! Plan filenames hash both the room and the agent. Read the stored
//! scope so deletion includes agents that have since been removed.
use super::{MAX_BYTES, Plans};
use serde::Deserialize;
use std::{
    fs,
    io::{self, BufReader, Read},
    path::Path,
};

#[derive(Deserialize)]
struct Scope {
    room: String,
    agent: String,
}

impl Plans {
    pub(crate) fn erase(&self, room: &str) -> io::Result<()> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| io::Error::other("Plan storage unavailable"))?;
        if !crate::storage::directory_exists(&self.root)? {
            return Ok(());
        }
        let mut owned = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let path = entry.path();
            if !plan_filename(&path) || !entry.file_type()?.is_file() {
                continue;
            }
            if let Some(scope) = read_scope(&path)?
                && scope.room == room
                && self.path(&scope.room, &scope.agent)? == path
            {
                owned.push(path);
            }
        }
        for file in owned {
            fs::remove_file(file)?;
        }
        self.changes.send_replace(());
        Ok(())
    }
}

fn plan_filename(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "json")
        && path.file_stem().is_some_and(|stem| {
            let bytes = stem.as_encoded_bytes();
            bytes.len() == 64 && bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

fn read_scope(path: &Path) -> io::Result<Option<Scope>> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err(io::Error::other("Cannot identify a plan record"));
    }
    Ok(Some(serde_json::from_reader(BufReader::new(
        file.take(MAX_BYTES + 1),
    ))?))
}
