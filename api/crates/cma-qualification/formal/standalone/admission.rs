#![feature(proc_macro_hygiene)]

#[path = "../../src/admission.rs"]
mod admission;

mod client {
    include!("../client/admission.rs");
}
