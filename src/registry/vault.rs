use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, bail};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce, aead::Aead};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use crate::util;

const NONCE: usize = 24;

/// The folder for everything that has to survive a restart. All files in it are encrypted with `MCPHAVEN_SECRET`.
pub struct Vault {
    folder: PathBuf,
    cipher: XChaCha20Poly1305,
}

impl Vault {
    pub fn open(folder: &Path, secret: &str) -> anyhow::Result<Self> {
        fs::create_dir_all(folder).with_context(|| format!("cannot create {}", folder.display()))?;
        Ok(Self::with_secret(folder, secret))
    }

    pub(super) fn with_secret(folder: &Path, secret: &str) -> Self {
        Self { folder: folder.into(), cipher: XChaCha20Poly1305::new(&Sha256::digest(secret)) }
    }

    pub(super) fn path(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    pub fn load<T: DeserializeOwned>(&self, name: &str) -> anyhow::Result<Option<T>> {
        let path = self.path(name);
        match fs::read(&path) {
            Ok(sealed) => self.unseal(&sealed, &path.display().to_string()).map(Some),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
        }
    }

    /// Replaces the file in one step, so a crash leaves either the old state or the new one.
    pub fn save(&self, name: &str, content: &impl Serialize) -> anyhow::Result<()> {
        let sealed = self.seal(content)?;
        let path = self.path(name);
        let draft = path.with_extension("new");
        let mut file = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&draft)?;
        file.write_all(&sealed)?;
        file.sync_all()?;
        fs::rename(&draft, &path)?;
        File::open(&self.folder)?.sync_all()?;
        Ok(())
    }

    pub fn seal(&self, content: &impl Serialize) -> anyhow::Result<Vec<u8>> {
        let nonce = util::random_bytes::<NONCE>();
        let plain = serde_json::to_vec(content)?;
        let Ok(sealed) = self.cipher.encrypt(&XNonce::from(nonce), plain.as_slice()) else { bail!("cannot encrypt") };
        Ok([nonce.as_slice(), &sealed].concat())
    }

    pub fn unseal<T: DeserializeOwned>(&self, sealed: &[u8], path: &str) -> anyhow::Result<T> {
        let Some((nonce, sealed)) = sealed.split_first_chunk::<NONCE>() else { bail!("{path} is damaged") };
        let Ok(plain) = self.cipher.decrypt(&XNonce::from(*nonce), sealed) else {
            bail!("cannot decrypt {path}: MCPHAVEN_SECRET is not the one it was written with");
        };
        serde_json::from_slice(&plain).with_context(|| format!("cannot parse {path}"))
    }
}
