#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_export_job_name_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(prefix => ensures home_export_job_prefix_rule(digest@, prefix)))]
pub fn home_export_job_prefix(digest: &[u8]) -> Option<&[u8]> {
    if digest.len() < 48 {
        return None;
    }
    Some(&digest[..48])
}
