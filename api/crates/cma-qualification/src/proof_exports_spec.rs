//! Expose the existing rules to the independent Verus crate.

pub mod proof_rules {
    pub mod admission {
        pub use crate::admission::*;
    }

    pub mod evidence_rules {
        pub use crate::evidence_rules::*;
    }

    pub mod pool_rules {
        pub use crate::pool_rules::*;
    }

    pub mod protocol {
        pub use crate::protocol::*;
    }

    pub mod scalars {
        pub use crate::scalars::*;
    }

    pub mod time_rules {
        pub use crate::time_rules::*;
    }
}
