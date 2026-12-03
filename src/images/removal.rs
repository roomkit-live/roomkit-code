//! An attachment store is flat. On Unix, pin both directories while removing
//! their entries so replacing either path with a symlink cannot redirect us.
use super::Images;
use roomkit::model::RoomId;
use std::io;

impl Images {
    #[cfg(unix)]
    pub(crate) fn erase(&self, room: &RoomId) -> io::Result<()> {
        use rustix::fs::{self, AtFlags, Dir, Mode, OFlags};
        use rustix::io::Errno;
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let root = match fs::open(&self.root, flags, Mode::empty()) {
            Err(Errno::NOENT) => return Ok(()),
            result => result?,
        };
        let name = crate::digest::sha256_hex(room.as_str());
        let dir = match fs::openat(&root, &name, flags, Mode::empty()) {
            Err(Errno::NOENT) => return Ok(()),
            result => result?,
        };
        // Finish enumeration before unlinking: deleting while reading a directory
        // can move remaining entries behind the directory stream's cursor.
        let mut names = Vec::new();
        for entry in Dir::read_from(&dir)? {
            let entry = entry?;
            if !matches!(entry.file_name().to_bytes(), b"." | b"..") {
                names.push(entry.file_name().to_owned());
            }
        }
        for name in names {
            fs::unlinkat(&dir, name, AtFlags::empty())?;
        }
        fs::unlinkat(root, name, AtFlags::REMOVEDIR)?;
        Ok(())
    }

    #[cfg(not(unix))]
    pub(crate) fn erase(&self, room: &RoomId) -> io::Result<()> {
        let dir = self.directory(room);
        if crate::storage::directory_exists(&self.root)? && crate::storage::directory_exists(&dir)?
        {
            std::fs::remove_dir_all(dir)?;
        }
        Ok(())
    }
}
