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
/// The state of earlier days is kept next to the file, for when someone deletes the wrong thing.
const DAYS_KEPT: usize = 14;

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
            Ok(sealed) => {
                let snapshot = store.unseal(&sealed)?;
                let is_old = snapshot.key.is_some();
                let registry = snapshot.into();
                // Reading an old file makes up what it does not contain, and that has to stay the same from now on.
                if is_old {
                    store.save(&registry)?;
                }
                registry
            }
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
        let sealed = self.seal(registry)?;
        // A copy for a rare day must not stand in the way of saving a login now.
        if let Err(error) = self.keep_yesterday() {
            tracing::warn!("cannot keep a copy of the earlier state: {error:#}");
        }
        let draft = self.path.with_extension("new");
        let mut file = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&draft)?;
        file.write_all(&sealed)?;
        file.sync_all()?;
        fs::rename(&draft, &self.path)?;
        File::open(self.path.parent().unwrap_or(Path::new(".")))?.sync_all()?;
        Ok(())
    }

    /// Before the first change of a day, puts the state it started with aside.
    fn keep_yesterday(&self) -> anyhow::Result<()> {
        let folder = self.path.with_file_name("earlier");
        let copy = folder.join(format!("haven-{}.bin", util::date(util::now())));
        if copy.exists() || !self.path.exists() {
            return Ok(());
        }
        fs::create_dir_all(&folder)?;
        // The file itself is never written to, only replaced, so a second name for it is as good as a copy.
        fs::hard_link(&self.path, &copy).or_else(|_| fs::copy(&self.path, &copy).map(drop))?;
        let mut copies: Vec<_> = fs::read_dir(&folder)?.filter_map(|entry| Some(entry.ok()?.path())).collect();
        copies.sort_unstable();
        for old in copies.iter().rev().skip(DAYS_KEPT) {
            fs::remove_file(old)?;
        }
        Ok(())
    }

    /// The whole state, encrypted: the content of the file, and of a backup.
    pub fn seal(&self, registry: &Registry) -> anyhow::Result<Vec<u8>> {
        let nonce = util::random_bytes::<NONCE>();
        let plain = serde_json::to_vec(&registry.snapshot())?;
        let Ok(sealed) = self.cipher.encrypt(&XNonce::from(nonce), plain.as_slice()) else {
            bail!("cannot encrypt the state");
        };
        Ok([nonce.as_slice(), &sealed].concat())
    }

    /// Opens a backup, which another gateway with another secret may have written.
    pub fn open_backup(sealed: &[u8], secret: &str) -> anyhow::Result<Registry> {
        let path = PathBuf::from("the backup");
        Self { path, cipher: XChaCha20Poly1305::new(&Sha256::digest(secret)) }.unseal(sealed).map(Registry::from)
    }

    fn unseal(&self, sealed: &[u8]) -> anyhow::Result<super::Snapshot> {
        let path = self.path.display();
        let Some((nonce, sealed)) = sealed.split_first_chunk::<NONCE>() else { bail!("{path} is damaged") };
        let Ok(plain) = self.cipher.decrypt(&XNonce::from(*nonce), sealed) else {
            bail!("cannot decrypt {path}: MCPHAVEN_SECRET is not the one it was written with");
        };
        serde_json::from_slice(&plain).with_context(|| format!("cannot parse {path}"))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::registry::{ServerSpec, Transport};

    fn example() -> ServerSpec {
        let headers = [("X-Api-Key".to_owned(), "very-secret".to_owned())].into();
        let url = "https://mcp.example.com/mcp".parse().unwrap();
        let transport = Transport::Http { url, headers, client: None };
        ServerSpec { name: "example".into(), enabled: true, hidden_tools: BTreeSet::default(), transport }
    }

    #[test]
    fn state_survives_a_restart_and_is_unreadable_on_disk() {
        let folder = tempfile::tempdir().unwrap();
        let (store, mut registry) = Store::open(folder.path(), "first secret").unwrap();
        registry.put(example());
        store.save(&registry).unwrap();

        let (_, reopened) = Store::open(folder.path(), "first secret").unwrap();
        assert_eq!(reopened.keys["default"].secret, registry.keys["default"].secret);
        assert_eq!(reopened.servers["example"].spec, example());

        let raw = fs::read(folder.path().join("haven.bin")).unwrap();
        assert!(!raw.windows(11).any(|window| window == b"very-secret"));
    }

    #[test]
    fn a_file_from_version_0_1_keeps_its_key() {
        let folder = tempfile::tempdir().unwrap();
        let (store, _) = Store::open(folder.path(), "secret").unwrap();
        let old =
            br#"{ "key": "old-key", "servers": [{ "name": "a", "enabled": true, "kind": "http", "url": "https://a.example/" },
            { "name": "b", "enabled": true, "kind": "local", "command": "npx" }] }"#;
        let nonce = [7; NONCE];
        let sealed = store.cipher.encrypt(&XNonce::from(nonce), old.as_slice()).unwrap();
        fs::write(folder.path().join("haven.bin"), [nonce.as_slice(), &sealed].concat()).unwrap();

        let (_, registry) = Store::open(folder.path(), "secret").unwrap();
        assert_eq!(registry.key("old-key").map(|(name, key)| (name, key.opens("a"))), Some(("default", true)));
        let home = |registry: &Registry| match &registry.servers["b"].spec.transport {
            Transport::Local { home, .. } => home.clone(),
            Transport::Http { .. } => unreachable!(),
        };
        let (_, again) = Store::open(folder.path(), "secret").unwrap();
        assert_eq!(home(&again), home(&registry), "a made-up folder name stays");
    }

    #[test]
    fn saving_works_without_a_place_for_earlier_states() {
        let folder = tempfile::tempdir().unwrap();
        let (store, mut registry) = Store::open(folder.path(), "secret").unwrap();
        fs::write(folder.path().join("earlier"), "in the way").unwrap();
        registry.put(example());
        store.save(&registry).unwrap();
        assert_eq!(Store::open(folder.path(), "secret").unwrap().1.servers.len(), 1);
    }

    #[test]
    fn the_state_a_day_started_with_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let (store, mut registry) = Store::open(folder.path(), "secret").unwrap();
        registry.put(example());
        store.save(&registry).unwrap();
        registry.remove("example");
        store.save(&registry).unwrap();
        let earlier: Vec<_> = fs::read_dir(folder.path().join("earlier")).unwrap().map(|entry| entry.unwrap().path()).collect();
        assert_eq!(earlier.len(), 1);
        let backup = fs::read(&earlier[0]).unwrap();
        assert!(Store::open_backup(&backup, "secret").unwrap().servers.is_empty(), "the state before the first change");
        assert!(Store::open_backup(&backup, "other").is_err());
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
