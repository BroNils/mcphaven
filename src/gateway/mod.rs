//! The hot path: `/mcp/<server>` with the key in a header, or `/mcp/<key>/<server>` for clients that cannot send one.
//!
//! Bodies pass unchanged, unless the person keeps some of the server's tools back. That keeps the gateway fast and lets every MCP protocol version through, including ones
//! newer than this code.

mod events;
mod headers;
mod list;
mod merged;
mod message;
mod proxy;
mod stats;
mod tap;
mod tools;

pub use events::is_event_stream;
pub use headers::presented_key;
pub use merged::{Clients, forget_quiet};
pub use proxy::{LARGEST_REQUEST, Target, forward, handle, handle_all, handle_short};
pub use stats::{Stats, Summary};
