#![feature(proc_macro_hygiene)]

extern crate self as cma_sandbox_domain;

#[path = "../../src/backup_retention.rs"]
pub mod backup_retention;

use vstd::prelude::*;

include!("../client/backup_retention_client.rs");
