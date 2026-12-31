#![feature(proc_macro_hygiene)]

extern crate self as cma_journey_probe;

#[path = "../../src/config/identifier.rs"]
pub mod config;

#[path = "../client/identifier_client.rs"]
mod identifier_client;
