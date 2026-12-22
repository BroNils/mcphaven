//! A folder and a user of its own for every program, so that none can read the keys and logins of another.

use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt, chown},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Mutex, PoisonError},
};

use anyhow::{Context, bail, ensure};
use tokio::process::Command;

/// Users of programs are numbered from here on. The numbers need no names.
const FIRST_USER: u32 = 20_000;

pub struct Homes {
    folder: PathBuf,
    /// Only root can start programs as someone else. A runner that is not, as in development, does without the wall.
    separate: bool,
    /// Held while a number is being given out.
    numbering: Mutex<()>,
}

pub struct Home {
    pub path: PathBuf,
    pub user: Option<u32>,
}

impl Homes {
    pub fn new(folder: PathBuf) -> Self {
        Self { folder, separate: rustix::process::geteuid().is_root(), numbering: Mutex::default() }
    }

    /// The program's folder, which is created when it is needed for the first time. Its owner is the program's user.
    pub fn open(&self, name: &str) -> anyhow::Result<Home> {
        let path = self.path(name)?;
        let _turn = self.numbering.lock().unwrap_or_else(PoisonError::into_inner);
        if let Ok(existing) = fs::symlink_metadata(&path) {
            ensure!(existing.is_dir(), "{} is not a folder", path.display());
            // Root's own folder is one whose creation was cut off before it got its owner.
            if !self.separate || existing.uid() >= FIRST_USER {
                return Ok(Home { path, user: self.separate.then_some(existing.uid()) });
            }
        } else {
            fs::DirBuilder::new().recursive(true).mode(0o711).create(&self.folder)?;
            fs::DirBuilder::new().mode(0o700).create(&path).with_context(|| format!("cannot create {}", path.display()))?;
        }
        if !self.separate {
            return Ok(Home { path, user: None });
        }
        let owners = fs::read_dir(&self.folder)?.filter_map(|entry| Some(entry.ok()?.metadata().ok()?.uid()));
        let user = owners.max().unwrap_or(0).max(FIRST_USER - 1) + 1;
        chown(&path, Some(user), Some(user))?;
        Ok(Home { path, user: Some(user) })
    }

    pub async fn remove(&self, name: &str) -> anyhow::Result<()> {
        let path = self.path(name)?;
        let Ok(existing) = fs::symlink_metadata(&path) else { return Ok(()) };
        if self.separate && existing.uid() >= FIRST_USER {
            // The runner has no right to look into the folder. Its owner has.
            let mut find = Command::new("find");
            find.arg(&path).args(["-mindepth", "1", "-delete"]).uid(existing.uid()).gid(existing.gid());
            let status = find.env_clear().env("PATH", "/usr/bin:/bin").stdin(Stdio::null()).status().await?;
            ensure!(status.success(), "cannot empty {}", path.display());
            fs::remove_dir(&path)?;
        } else {
            tokio::fs::remove_dir_all(&path)
                .await
                .or_else(|error| if error.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(error) })?;
        }
        Ok(())
    }

    fn path(&self, name: &str) -> anyhow::Result<PathBuf> {
        if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit()) {
            bail!("“{name}” cannot be the name of a folder");
        }
        Ok(Path::new(&self.folder).join(name))
    }
}
