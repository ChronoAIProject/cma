// The standalone root checks the same client against the original outcome module.
extern crate self as cmaeg_media;

#[path = "../src/media/transform/outcome.rs"]
pub mod outcome;

pub mod media {
    pub mod transform {
        pub use crate::outcome;
    }
}

include!("client/client.rs");
