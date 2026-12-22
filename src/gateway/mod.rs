//! The hot path: `/mcp/<key>/<server>`.
//!
//! Bodies are never parsed. That keeps the gateway fast and lets every MCP protocol version through, including ones
//! newer than this code.

mod headers;
mod list;
mod proxy;
mod stats;

pub use list::list;
pub use proxy::{LARGEST_REQUEST, Target, forward, handle};
pub use stats::{Stats, Summary};
