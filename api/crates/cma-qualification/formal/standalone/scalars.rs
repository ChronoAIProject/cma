#![feature(proc_macro_hygiene)]

extern crate self as cma_qualification;

#[path = "../../src/scalars.rs"]
mod scalars;

pub mod proof_rules {
    pub mod scalars {
        pub use crate::scalars::*;
    }
}

mod client {
    include!("../client/scalars_client.rs");
}
