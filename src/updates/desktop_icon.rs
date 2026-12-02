//! XDG registrations for compositors that look up a window's icon by its app ID.
use std::{fs, io, os::unix::fs::symlink, path::Path};

pub(super) fn register(root: &Path) -> io::Result<()> {
    let share = crate::config::xdg_data_home()
        .ok_or_else(|| io::Error::other("Missing user data directory"))?;
    let managed = root.join("desktop");
    fs::create_dir_all(&managed)?;
    if !fs::symlink_metadata(&managed)?.is_dir() {
        return Err(io::Error::other("Expected a managed desktop directory"));
    }
    for (name, destination, content) in [
        (
            "live.roomkit.Code.desktop",
            "applications/live.roomkit.Code.desktop",
            include_bytes!("assets/live.roomkit.Code.desktop").as_slice(),
        ),
        (
            "roomkit-mark.svg",
            "icons/hicolor/scalable/apps/live.roomkit.Code.svg",
            include_bytes!("assets/roomkit-mark.svg").as_slice(),
        ),
    ] {
        let own = managed.join(name);
        let unchanged = fs::symlink_metadata(&own)
            .is_ok_and(|m| m.is_file() && m.len() == content.len() as u64)
            && fs::read(&own).is_ok_and(|bytes| bytes == content);
        if !unchanged {
            crate::storage::write_atomic(&own, content)?;
        }
        let link = share.join(destination);
        fs::create_dir_all(
            link.parent()
                .ok_or_else(|| io::Error::other("Missing icon directory"))?,
        )?;
        match symlink(&own, &link) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            result => result?,
        }
    }
    Ok(())
}
