use std::time::Duration;

use crate::agent_sandbox::model::dns_label;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_bootstrap_spec.rs");

pub const RUNTIME_BOOTSTRAP_LABEL: &str = "dev.chrono.cma.runtime-bootstrap";
pub const RUNTIME_HOME_LAYOUT_LABEL: &str = "dev.chrono.cma.home-layout";
pub const NATIVE_ASSIGNMENT_DEADLINE: Duration = Duration::from_secs(30);
pub const MAX_RUNTIME_BOOTSTRAP_BYTES: usize = 64 * 1024;
pub const RUNTIME_BOOTSTRAP_SOCKET: &str = "/var/lib/cma-runtime/assignment.sock";

// Rule — Accept a Pod UID exactly when its bytes satisfy the DNS label grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == pod_uid_rule(value.spec_bytes())))]
pub fn valid_pod_uid(value: &str) -> bool {
    dns_label(value)
}
