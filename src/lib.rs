//! Work through the findings of AI review bots on pull requests.
//!
//! The binary is `rlp`; this library holds everything it does, so the tests
//! can drive it without a process.

pub mod app;
pub mod bots;
pub mod cli;
pub mod cmux;
pub mod config;
pub mod forge;
pub mod matcher;
pub mod mcp;
pub mod overview;
pub mod plugin;
pub mod pr_ref;
pub mod replies;
pub mod rules;
pub mod store;
mod text;
