//! `npx` stays around while the server it started runs, and needs more memory than most servers. With a process per client
//! that would be paid for every client. So the first start notes what `npx` ran in the end, and later ones run just that.
//! They are also faster, and all clients get the same version.

use std::{ffi::OsString, fs, io, os::unix::ffi::OsStringExt, os::unix::fs::PermissionsExt, path::Path};

use base64::{Engine, engine::general_purpose::STANDARD};
use tokio::process::Command;

use super::Definition;

const FILE: &str = ".npx-shell";
const SIGN: &[u8] = b"mcphaven-shortcut ";

/// npm runs commands with the shell it is told to use. This one tells the runner about them first. The servers of others
/// that a server may start through `npx` are not meant, so it is gone from the environment afterwards.
const SHELL: &str = r#"#!/bin/sh
unset npm_config_script_shell
if [ "$npm_lifecycle_event" = npx ] && [ "$1" = -c ]; then
  echo "mcphaven-shortcut $(printf %s "$2" | base64 | tr -d '\n') $(env -0 | base64 | tr -d '\n')"
fi
exec sh "$@"
"#;

/// What `npx` ran, and with which environment.
pub struct Shortcut {
    script: OsString,
    environment: Vec<(OsString, OsString)>,
}

/// Puts the shell where every program can run it.
pub fn prepare(folder: &Path) -> io::Result<()> {
    let path = folder.join(FILE);
    fs::write(&path, SHELL)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
}

/// Asks for a shortcut, if this is a command that has one.
pub fn ask(command: &mut Command, definition: &Definition, folder: &Path) {
    if Path::new(&definition.command).file_name().is_some_and(|name| name == "npx") {
        command.env("npm_config_script_shell", folder.join(FILE));
    }
}

/// Reads the shortcut from a line of the program's output.
pub fn read(line: &[u8]) -> Option<Shortcut> {
    let (script, environment) = str::from_utf8(line.strip_prefix(SIGN)?).ok()?.split_once(' ')?;
    let environment = STANDARD.decode(environment).ok()?;
    let environment = environment.split(|byte| *byte == 0).filter_map(|variable| {
        let sign = variable.iter().position(|byte| *byte == b'=')?;
        Some((OsString::from_vec(variable[..sign].to_vec()), OsString::from_vec(variable[sign + 1..].to_vec())))
    });
    Some(Shortcut { script: OsString::from_vec(STANDARD.decode(script).ok()?), environment: environment.collect() })
}

impl Shortcut {
    pub fn command(&self) -> Command {
        let mut command = Command::new("sh");
        command.arg("-c").arg(&self.script).env_clear().envs(self.environment.iter().map(|(name, value)| (name, value)));
        command
    }
}
