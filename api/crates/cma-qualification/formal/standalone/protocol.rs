#![feature(proc_macro_hygiene)]

#[path = "../../src/admission.rs"]
mod admission;

pub use admission::RevokeCase;

#[path = "../../src/protocol.rs"]
mod protocol;

mod client {
    include!("../client/protocol.rs");
}
