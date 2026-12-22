//! The hot path: `/mcp/<server>` with the key in a header, or `/mcp/<key>/<server>` for clients that cannot send one.
//!
//! Bodies are not parsed, unless the person has hidden some of the server's tools. That keeps the gateway fast and lets every MCP protocol version through, including ones
//! newer than this code.

mod failures;
mod headers;
mod list;
mod proxy;
mod stats;
mod tools;

pub use failures::{Failure, Failures};
pub use headers::presented_key;
pub use list::list;
pub use proxy::{LARGEST_REQUEST, Target, forward, handle, handle_short};
pub use stats::{Stats, Summary};
