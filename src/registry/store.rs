use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, bail};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce, aead::Aead};
use sha2::{Digest, Sha256};

use super::Registry;
use crate::util;

const NONCE: usize = 24;

/// The state file. It holds API keys and refresh tokens, so all of it is encrypted.
pub struct Store {
    path: PathBuf,
    cipher: XChaCha20Poly1305,
}

impl Store {
    pub fn open(folder: &Path, secret: &str) -> anyhow::Result<(Self, Registry)> {
        fs::create_dir_all(folder).with_context(|| format!("cannot create {}", folder.display()))?;
        let store = Self { path: folder.join("haven.bin"), cipher: XChaCha20Poly1305::new(&Sha256::digest(secret)) };
        let registry = match fs::read(&store.path) {
            Ok(sealed) => store.unseal(&sealed)?,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let registry = Registry::empty();
                store.save(&registry)?;
                registry
            }
            Err(error) => return Err(error).with_context(|| format!("cannot read {}", store.path.display())),
        };
        Ok((store, registry))
    }

    /// Replaces the file in one step, so a crash leaves either the old state or the new one.
    pub fn save(&self, registry: &Registry) -> anyhow::Result<()> {
        let nonce = util::random_bytes::<NONCE>();
        let plain = serde_json::to_vec(&registry.snapshot())?;
        let Ok(sealed) = self.cipher.encrypt(&XNonce::from(nonce), plain.as_slice()) else {
            bail!("cannot encrypt the state");
        };
        let draft = self.path.with_extension("new");
        let mut file = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&draft)?;
        file.write_all(&nonce)?;
        file.write_all(&sealed)?;
        file.sync_all()?;
        fs::rename(&draft, &self.path)?;
        File::open(self.path.parent().unwrap_or(Path::new(".")))?.sync_all()?;
        Ok(())
    }

    fn unseal(&self, sealed: &[u8]) -> anyhow::Result<Registry> {
        let path = self.path.display();
        let Some((nonce, sealed)) = sealed.split_first_chunk::<NONCE>() else { bail!("{path} is damaged") };
        let Ok(plain) = self.cipher.decrypt(&XNonce::from(*nonce), sealed) else {
            bail!("cannot decrypt {path}: MCPHAVEN_SECRET is not the one it was written with");
        };
        let snapshot: super::Snapshot = serde_json::from_slice(&plain).with_context(|| format!("cannot parse {path}"))?;
        Ok(snapshot.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{ServerSpec, Transport};

    fn example() -> ServerSpec {
        let headers = [("X-Api-Key".to_owned(), "very-secret".to_owned())].into();
        let url = "https://mcp.example.com/mcp".parse().unwrap();
        ServerSpec { name: "example".into(), enabled: true, transport: Transport::Http { url, headers, client: None } }
    }

    #[test]
    fn state_survives_a_restart_and_is_unreadable_on_disk() {
        let folder = tempfile::tempdir().unwrap();
        let (store, mut registry) = Store::open(folder.path(), "first secret").unwrap();
        registry.put(example());
        store.save(&registry).unwrap();

        let (_, reopened) = Store::open(folder.path(), "first secret").unwrap();
        assert_eq!(reopened.key, registry.key);
        assert_eq!(reopened.servers["example"].spec, example());

        let raw = fs::read(folder.path().join("haven.bin")).unwrap();
        assert!(!raw.windows(11).any(|window| window == b"very-secret"));
    }

    #[test]
    fn the_wrong_secret_is_refused_instead_of_starting_empty() {
        let folder = tempfile::tempdir().unwrap();
        Store::open(folder.path(), "first secret").unwrap();
        let error = Store::open(folder.path(), "second secret").err().unwrap();
        assert!(error.to_string().contains("MCPHAVEN_SECRET"));
    }

    #[test]
    fn a_login_stays_with_its_address() {
        let mut registry = Registry::empty();
        registry.put(example());
        registry.servers["example"].live.set_needs_login(true);

        let mut renamed_key = example();
        let Transport::Http { headers, .. } = &mut renamed_key.transport else { unreachable!() };
        headers.clear();
        registry.put(renamed_key);
        assert!(registry.servers["example"].live.needs_login(), "same address keeps its state");

        let mut moved = example();
        let Transport::Http { url, .. } = &mut moved.transport else { unreachable!() };
        *url = "https://elsewhere.example.net/mcp".parse().unwrap();
        registry.put(moved);
        assert!(!registry.servers["example"].live.needs_login(), "a new address starts clean");
    }
}
