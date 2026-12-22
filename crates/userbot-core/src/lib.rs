#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod commands;
pub mod config;
pub mod db;
pub mod domain;
pub mod error;
pub mod logging;
pub mod secret;
pub mod telegram;
pub mod time;

pub use error::CoreError;
