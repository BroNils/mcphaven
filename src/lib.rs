//! One self-hosted address for many MCP servers.
//!
//! The binary has three roles. `serve` is the public side: it owns the server list and every login, and forwards
//! MCP traffic byte for byte. `runner` starts local (stdio) servers in a separate container that never sees those
//! logins, and exposes them over HTTP to `serve` only. `browser` is a browser that the dashboard shows, for logins of
//! local servers.

pub mod activity;
pub mod admin;
pub mod browser;
mod catalog;
pub mod config;
mod definitions;
pub mod error;
pub mod gateway;
mod notify;
pub mod oauth;
mod outside;
mod packages;
pub mod probe;
pub mod registry;
pub mod runner;
pub mod serve;
pub mod state;
mod upstream;
mod util;
mod web;
