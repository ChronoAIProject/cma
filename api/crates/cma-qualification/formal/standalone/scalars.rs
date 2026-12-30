#![feature(proc_macro_hygiene)]

#[path = "../../src/scalars.rs"]
mod scalars;

mod client {
    include!("../client/scalars.rs");
}
