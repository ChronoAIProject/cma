//! Wire contract for a create attempt refused before its handler is called.

pub const CREATE_PATHS: [&str; 2] = ["/api/v1/agents", "/api/v1/sandboxes"];
pub const HEADER: &str = "cma-create-attempt";
pub const NOT_ADMITTED: &str = "not-admitted-v1";
