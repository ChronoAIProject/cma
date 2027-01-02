#![feature(proc_macro_hygiene)]

#[path = "../../src/decisions.rs"]
mod decisions;

extern crate self as cma_ops;

pub use decisions::*;

mod client {
    include!("../client/task_client.rs");
}
