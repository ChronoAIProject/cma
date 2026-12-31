#![feature(proc_macro_hygiene)]

extern crate self as cma_qualification;

#[path = "../../src/admission.rs"]
mod admission;

pub use admission::RevokeCase;

#[path = "../../src/protocol.rs"]
mod protocol;

pub mod proof_rules {
    pub mod admission {
        pub use crate::admission::*;
    }
    pub mod protocol {
        pub use crate::protocol::*;
    }
}

mod client {
    include!("../client/protocol_client.rs");
}
