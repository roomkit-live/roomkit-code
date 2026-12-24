//! Managed installations rest on links and on replacing files in use, which
//! Windows does not allow. RoomKit Code is not installed or updated by itself
//! there yet: the person replaces the program.
use super::*;
use std::path::Path;

const UNAVAILABLE: &str = "RoomKit Code does not install or update itself on Windows yet. Build the new version from its sources";

#[derive(Clone, Debug)]
pub struct Installation {
    pub bin: PathBuf,
}

pub fn digest(_: &Path) -> Result<String> {
    Err(UNAVAILABLE.into())
}

impl Installation {
    pub fn root(&self) -> PathBuf {
        self.bin.clone()
    }

    pub fn detect(_: &Path) -> Option<Self> {
        None
    }

    pub fn previous(&self) -> Result<String> {
        Err(UNAVAILABLE.into())
    }

    pub fn ensure_current(&self, _: &Path) -> Result<()> {
        Err(UNAVAILABLE.into())
    }

    pub fn activate(&self, _: &Path, _: &str, _: &str, _: Option<&Path>) -> Result<()> {
        Err(UNAVAILABLE.into())
    }

    pub fn rollback(&self, _: &Path, _: &str) -> Result<()> {
        Err(UNAVAILABLE.into())
    }
}
