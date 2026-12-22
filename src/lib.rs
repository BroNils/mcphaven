//! One self-hosted address for many MCP servers.
//!
//! The binary has two roles. `serve` is the public side: it owns the server list and every login, and forwards
//! MCP traffic byte for byte. `runner` starts local (stdio) servers in a separate container that never sees those
//! logins, and exposes them over HTTP to `serve` only.

pub mod admin;
pub mod config;
pub mod error;
pub mod gateway;
pub mod oauth;
pub mod probe;
pub mod registry;
pub mod runner;
pub mod serve;
pub mod state;
mod util;
mod web;
