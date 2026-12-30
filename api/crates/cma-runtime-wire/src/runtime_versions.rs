//! Build-validated constants share the publisher's explicit version declaration.

pub const RUNTIME_CONTRACT_VERSION: &str = env!("CMA_RUNTIME_CONTRACT_VERSION");
pub const RUNTIME_BOOTSTRAP_VERSION_LABEL: &str = env!("CMA_RUNTIME_BOOTSTRAP_VERSION");
pub const RUNTIME_HOME_LAYOUT_VERSION: &str = env!("CMA_RUNTIME_HOME_LAYOUT_VERSION");

pub const RUNTIME_BOOTSTRAP_VERSION: u16 =
    match u16::from_str_radix(RUNTIME_BOOTSTRAP_VERSION_LABEL, 10) {
        Ok(version) => version,
        Err(_) => panic!("runtime bootstrap version must be validated by the build script"),
    };
