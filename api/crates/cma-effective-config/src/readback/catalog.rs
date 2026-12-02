//! Compiled identity of the complete switch registry used by this build.

pub const DIGEST: &str = env!("CMA_SWITCH_CATALOG_DIGEST");

pub fn version() -> u16 {
    env!("CMA_SWITCH_CATALOG_VERSION")
        .parse()
        .expect("validated catalog version")
}
