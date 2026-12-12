//! Core image processing, PDF handling, configuration and printing logic.
//!
//! This module is deliberately free of any UI code so it can be unit-tested
//! and reused by other frontends.

pub mod config;
pub mod detect;
pub mod document;
pub mod layout;
pub mod printing;
pub mod rotation;
pub mod types;
pub mod update;
