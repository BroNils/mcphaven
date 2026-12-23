use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::ensure;

use super::{Registry, Snapshot, VERSION, Vault};
use crate::util;

const FILE: &str = "haven.bin";
/// The state of earlier days is kept next to the file, for when someone deletes the wrong thing.
const DAYS_KEPT: usize = 14;

/// The state file: servers, their API keys and logins, and the clients' keys.
pub struct Store(Arc<Vault>);

impl Store {
    pub fn open(vault: Arc<Vault>) -> anyhow::Result<(Self, Registry)> {
        let store = Self(vault);
        let Some(snapshot) = store.0.load::<Snapshot>(FILE)? else {
            let registry = Registry::empty();
            store.save(&registry)?;
            return Ok((store, registry));
        };
        let is_old = snapshot.version < VERSION;
        let registry = restore(snapshot)?;
        // Reading an old file makes up what it does not contain, and that has to stay the same from now on.
        if is_old {
            store.save(&registry)?;
        }
        Ok((store, registry))
    }

    pub fn save(&self, registry: &Registry) -> anyhow::Result<()> {
        // A copy for a rare day must not stand in the way of saving a login now.
        if let Err(error) = self.keep_yesterday() {
            tracing::warn!("cannot keep a copy of the earlier state: {error:#}");
        }
        self.0.save(FILE, &registry.snapshot())
    }

    /// Before the first change of a day, puts the state it started with aside.
    fn keep_yesterday(&self) -> anyhow::Result<()> {
        let (path, folder) = (self.0.path(FILE), self.0.path("earlier"));
        let copy = folder.join(format!("haven-{}.bin", util::date(util::now())));
        if copy.exists() || !path.exists() {
            return Ok(());
        }
        fs::create_dir_all(&folder)?;
        // The file itself is never written to, only replaced, so a second name for it is as good as a copy.
        fs::hard_link(&path, &copy).or_else(|_| fs::copy(&path, &copy).map(drop))?;
        let mut copies: Vec<PathBuf> = fs::read_dir(&folder)?.filter_map(|entry| Some(entry.ok()?.path())).collect();
        copies.sort_unstable();
        for old in copies.iter().rev().skip(DAYS_KEPT) {
            fs::remove_file(old)?;
        }
        Ok(())
    }

    /// The whole state, encrypted: the content of the file, and of a backup.
    pub fn seal(&self, registry: &Registry) -> anyhow::Result<Vec<u8>> {
        self.0.seal(&registry.snapshot())
    }

    /// Opens a backup, which another gateway with another secret may have written.
    pub fn open_backup(sealed: &[u8], secret: &str) -> anyhow::Result<Registry> {
        restore(Vault::with_secret(Path::new(""), secret).unseal(sealed, "the backup")?)
    }
}

fn restore(snapshot: Snapshot) -> anyhow::Result<Registry> {
    ensure!(snapshot.version <= VERSION, "the state was written by a newer version of mcphaven");
    Ok(snapshot.into())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::registry::{LoginOptions, ServerSpec, Transport};

    fn open(folder: &tempfile::TempDir, secret: &str) -> anyhow::Result<(Store, Registry)> {
        Store::open(Arc::new(Vault::open(folder.path(), secret)?))
    }

    fn example() -> ServerSpec {
        let headers = [("X-Api-Key".to_owned(), "very-secret".to_owned())].into();
        let url = "https://mcp.example.com/mcp".parse().unwrap();
        let transport = Transport::Http { url, headers, client: None, login: LoginOptions::default() };
        ServerSpec { name: "example".into(), enabled: true, hidden_tools: BTreeSet::default(), guard: false, transport }
    }

    #[test]
    fn state_survives_a_restart_and_is_unreadable_on_disk() {
        let folder = tempfile::tempdir().unwrap();
        let (store, mut registry) = open(&folder, "first secret").unwrap();
        registry.put(example());
        store.save(&registry).unwrap();

        let (_, reopened) = open(&folder, "first secret").unwrap();
        assert_eq!(reopened.keys["default"].secret, registry.keys["default"].secret);
        assert_eq!(reopened.servers["example"].spec, example());

        let raw = fs::read(folder.path().join("haven.bin")).unwrap();
        assert!(!raw.windows(11).any(|window| window == b"very-secret"));
    }

    #[test]
    fn a_file_from_version_0_1_keeps_its_key() {
        let folder = tempfile::tempdir().unwrap();
        let (store, _) = open(&folder, "secret").unwrap();
        let old =
            br#"{ "key": "old-key", "servers": [{ "name": "a", "enabled": true, "kind": "http", "url": "https://a.example/" },
            { "name": "b", "enabled": true, "kind": "local", "command": "npx" }] }"#;
        let old: serde_json::Value = serde_json::from_slice(old).unwrap();
        store.0.save(FILE, &old).unwrap();

        let (_, registry) = open(&folder, "secret").unwrap();
        assert_eq!(registry.key("old-key").map(|(name, key)| (name, key.opens("a"))), Some(("default", true)));
        let home = |registry: &Registry| match &registry.servers["b"].spec.transport {
            Transport::Local { home, .. } => home.clone(),
            Transport::Http { .. } => unreachable!(),
        };
        let (_, again) = open(&folder, "secret").unwrap();
        assert_eq!(home(&again), home(&registry), "a made-up folder name stays");
    }

    #[test]
    fn a_file_from_the_future_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let (store, _) = open(&folder, "secret").unwrap();
        store.0.save(FILE, &serde_json::json!({ "version": VERSION + 1, "servers": [], "more": 1 })).unwrap();
        assert!(open(&folder, "secret").err().unwrap().to_string().contains("newer version"));
    }

    #[test]
    fn saving_works_without_a_place_for_earlier_states() {
        let folder = tempfile::tempdir().unwrap();
        let (store, mut registry) = open(&folder, "secret").unwrap();
        fs::write(folder.path().join("earlier"), "in the way").unwrap();
        registry.put(example());
        store.save(&registry).unwrap();
        assert_eq!(open(&folder, "secret").unwrap().1.servers.len(), 1);
    }

    #[test]
    fn the_state_a_day_started_with_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let (store, mut registry) = open(&folder, "secret").unwrap();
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
        open(&folder, "first secret").unwrap();
        let error = open(&folder, "second secret").err().unwrap();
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
