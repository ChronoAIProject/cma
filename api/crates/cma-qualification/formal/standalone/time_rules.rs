extern crate self as cma_qualification;

#[path = "../../src/time_rules.rs"]
mod time_rules;

pub mod proof_rules {
    pub mod time_rules {
        pub use crate::time_rules::*;
    }
}

mod client {
    include!("../client/time_rules_client.rs");
}
