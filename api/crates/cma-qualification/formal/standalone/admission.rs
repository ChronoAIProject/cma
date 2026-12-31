#![feature(proc_macro_hygiene)]

extern crate self as cma_qualification;

#[path = "../../src/admission.rs"]
mod admission;

pub mod proof_rules {
    pub mod admission {
        pub use crate::admission::*;
    }
}

mod client {
    include!("../client/admission_client.rs");
}
