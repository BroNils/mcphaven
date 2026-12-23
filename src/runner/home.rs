//! A folder and a user of its own for every program, so that none can read the keys and logins of another.

use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, chown},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Mutex, PoisonError},
};

use anyhow::{Context, bail, ensure};
use tokio::process::Command;

use super::shortcut;

/// Users of programs are numbered from here on. The numbers need no names.
pub const FIRST_USER: u32 = 20_000;
/// Remembers the number for the next user. Numbers are not used twice, because something of a removed program could be
/// left that belongs to the old user. The name cannot be that of a home.
const NEXT_USER: &str = ".next-user";

pub struct Homes {
    folder: PathBuf,
    /// Only root can start programs as someone else. A runner that is not, as in development, does without the wall.
    separate: bool,
    /// Held while a number is being given out.
    numbering: Mutex<()>,
}

#[derive(Clone)]
pub struct Home {
    pub path: PathBuf,
    pub user: Option<u32>,
}

impl Homes {
    pub fn open_all(folder: PathBuf) -> anyhow::Result<Self> {
        let separate = rustix::process::geteuid().is_root();
        let prepare = || {
            fs::create_dir_all(&folder)?;
            if separate {
                // The volume may have come with other ideas. Programs may pass through, but not look around.
                chown(&folder, Some(0), Some(0))?;
                fs::set_permissions(&folder, fs::Permissions::from_mode(0o711))?;
            }
            io::Result::Ok(())
        };
        prepare().and_then(|()| shortcut::prepare(&folder)).with_context(|| format!("cannot use {}", folder.display()))?;
        Ok(Self { folder, separate, numbering: Mutex::default() })
    }

    /// The program's folder, which is created when it is needed for the first time. Its owner is the program's user.
    pub fn open(&self, name: &str) -> anyhow::Result<Home> {
        let path = self.path(name)?;
        let _turn = self.numbering.lock().unwrap_or_else(PoisonError::into_inner);
        if let Ok(existing) = fs::symlink_metadata(&path) {
            ensure!(existing.is_dir(), "{} is not a folder", path.display());
            if !self.separate || existing.uid() >= FIRST_USER {
                return Ok(Home { path, user: self.separate.then_some(existing.uid()) });
            }
            // Its creation was cut off before it got its owner, so nobody has put anything into it.
            fs::remove_dir_all(&path)?;
        }
        let user = if self.separate { Some(self.new_user()?) } else { None };
        let temporary = path.join("tmp");
        for folder in [&path, &temporary] {
            fs::DirBuilder::new().mode(0o700).create(folder).with_context(|| format!("cannot create {}", folder.display()))?;
        }
        // From the inside out: once the folder is handed over, the runner has no more business in it.
        for folder in [&temporary, &path] {
            chown(folder, user, user)?;
        }
        Ok(Home { path, user })
    }

    fn new_user(&self) -> anyhow::Result<u32> {
        let counter = self.folder.join(NEXT_USER);
        let next = match fs::read_to_string(&counter) {
            Ok(text) => text.trim().parse().context("the counter for users is damaged")?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => FIRST_USER,
            Err(error) => return Err(error.into()),
        };
        fs::write(&counter, (next + 1).to_string())?;
        Ok(next)
    }

    /// Deletes a program's folder. The program must have ended.
    pub async fn remove(&self, name: &str) -> anyhow::Result<()> {
        let path = self.path(name)?;
        let Ok(existing) = fs::symlink_metadata(&path) else { return Ok(()) };
        if self.separate && existing.uid() < FIRST_USER {
            // Never handed over, so it is empty and nobody's.
            fs::remove_dir_all(&path)?;
            return Ok(());
        }
        let home = Home { path, user: self.separate.then_some(existing.uid()) };
        home.end_everything().await;
        // The runner has no right to look into the folder. Its owner has. Some caches are made read-only.
        let script = r#"chmod -R u+rwX "$0"; find "$0" -mindepth 1 -delete"#;
        let status = home.shell(script).arg(&home.path).status().await?;
        ensure!(status.success(), "cannot empty {}", home.path.display());
        fs::remove_dir(&home.path)?;
        Ok(())
    }

    fn path(&self, name: &str) -> anyhow::Result<PathBuf> {
        if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit()) {
            bail!("“{name}” cannot be the name of a folder");
        }
        Ok(Path::new(&self.folder).join(name))
    }
}

impl Home {
    /// Ends what the program's user still runs. A process can leave the program's group, but not its user.
    pub async fn end_everything(&self) {
        if self.user.is_some()
            && let Err(error) = self.shell("kill -KILL -1").status().await
        {
            tracing::error!("cannot end the processes of {}: {error}", self.path.display());
        }
    }

    /// Runs a script as the program's user.
    fn shell(&self, script: &str) -> Command {
        let mut shell = Command::new("sh");
        shell.args(["-c", script]).env_clear().env("PATH", "/usr/bin:/bin").stdin(Stdio::null()).stderr(Stdio::null());
        if let Some(user) = self.user {
            shell.uid(user).gid(user);
        }
        shell
    }
}
