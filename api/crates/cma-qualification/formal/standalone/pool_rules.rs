#![feature(proc_macro_hygiene)]

#[path = "../../src/pool_rules.rs"]
mod pool_rules;

mod client {
    include!("../client/pool_rules.rs");
}
