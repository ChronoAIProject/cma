#![feature(proc_macro_hygiene)]

#[path = "../../src/config/identifier.rs"]
pub mod config;

#[path = "../client/identifier_client.rs"]
mod identifier_client;
