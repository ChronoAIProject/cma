#![feature(proc_macro_hygiene)]

extern crate self as cma_sandbox_domain;

#[path = "../../src/key_expiry.rs"]
pub mod key_expiry;

#[path = "../../src/retirement_expiry_evidence.rs"]
pub mod retirement_expiry_evidence;

use vstd::prelude::*;

include!("../client/key_expiry_client.rs");
