#![feature(proc_macro_hygiene)]

#[path = "../../src/scalars.rs"]
mod scalars;

#[path = "../../src/evidence_rules.rs"]
mod evidence_rules;

mod client {
    include!("../client/evidence_rules.rs");
}
