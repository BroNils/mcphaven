//! Logging in to MCP servers on the person's behalf (OAuth 2.1 as profiled by the MCP authorization spec).

mod discovery;
mod login;
mod token;

pub use login::{PendingLogins, callback, client_metadata, start};
pub use token::{Credentials, keep_alive, renew};
