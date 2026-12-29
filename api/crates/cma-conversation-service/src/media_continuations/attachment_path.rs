//! Path recorded in an original media upload receipt.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("attachment_path_spec.rs");

// Rule — The receipt path contains the supplied Agent, upload identity and filename in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_path_rule(agent, upload, name, &result)))]
pub fn attachment_path(agent: &str, upload: &str, name: &str) -> String {
    let separator = "/";
    let mut path = "/home/attachments/".to_string();
    path.push_str(agent);
    path.push_str(separator);
    path.push_str(upload);
    path.push_str(separator);
    path.push_str(name);
    path
}
