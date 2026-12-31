#![feature(proc_macro_hygiene)]

extern crate self as cma_qualification;

#[path = "../../src/scalars.rs"]
mod scalars;

#[path = "../../src/evidence_rules.rs"]
mod evidence_rules;

pub mod proof_rules {
    pub mod evidence_rules {
        pub use crate::evidence_rules::*;
    }
}

mod client {
    include!("../client/evidence_rules_client.rs");
}
