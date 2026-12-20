//! The AI assistant core (ROADMAP 12, packages A1-A3): tools the model may call, what is sent
//! and how it is redacted, and proposals the player approves. No network and no model backend
//! live here yet; a backend (A4) calls [`tools::call`] and the pure builders.

// The backends and the panel that call these come in later packages.
#![allow(dead_code)]

pub mod acp;
pub mod chat;
pub mod context;
pub mod files;
pub mod mcp;
pub mod openai;
pub mod patch;
pub mod proposals;
pub mod redact;
pub mod skills;
pub mod store;
pub mod tools;

pub use proposals::{State, run};

#[cfg(test)]
mod acp_tests;
#[cfg(test)]
mod mcp_tests;
#[cfg(test)]
mod openai_tests;
#[cfg(test)]
mod panel_tests;
#[cfg(test)]
mod tools_tests;

#[cfg(test)]
mod hardening_tests;
#[cfg(test)]
mod patch_tests;
#[cfg(test)]
mod proposals_tests;

#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod setup_tests;
