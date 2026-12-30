#![feature(proc_macro_hygiene)]

extern crate self as cma_sandbox_domain;

#[path = "../../src/key_expiry.rs"]
pub mod key_expiry;

use vstd::prelude::*;

include!("../client/key_expiry_client.rs");
