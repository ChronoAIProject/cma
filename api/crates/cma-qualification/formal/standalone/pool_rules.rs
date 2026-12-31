#![feature(proc_macro_hygiene)]

extern crate self as cma_qualification;

#[path = "../../src/pool_rules.rs"]
mod pool_rules;

pub mod proof_rules {
    pub mod pool_rules {
        pub use crate::pool_rules::*;
    }
}

mod client {
    include!("../client/pool_rules_client.rs");
}
