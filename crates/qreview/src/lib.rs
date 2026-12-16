//! qreview — local code review for a Git series, with the Gerrit model.
//!
//! The binary is a thin shell over this library: it parses the arguments,
//! starts the server, and opens the browser. Everything the review needs
//! lives here, so it can be tested without a process.

pub mod agent;
pub mod anchor;
pub mod api;
pub mod asciidoc;
pub mod assets;
pub mod comments;
pub mod commitmsg;
pub mod config;
pub mod diff;
pub mod events;
pub mod export;
pub mod gerrit;
pub mod git;
pub mod highlight;
pub mod lang;
pub mod launch;
pub mod linemap;
pub mod markdown;
pub mod migrate;
pub mod model;
pub mod offsets;
pub mod patchset;
pub mod rebase;
pub mod reflog;
pub mod repo;
pub mod report;
pub mod series;
pub mod session;
pub mod sound;
pub mod status;
pub mod store;
pub mod theme;
pub mod trace;
pub mod update;
pub mod version;
pub mod worktree;

#[cfg(test)]
mod testutil;
