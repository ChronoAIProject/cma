use cma_sandbox_domain::{
    sandbox_validation::*, status::SandboxStatus,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_provisioning_execution_bounds(command: u64, total: u64, depth: u32) {
    let fits = provisioning_execution_bounds(command, total, depth);
    assert(fits == (1 <= command <= 600 && command <= total <= 1_800 && 1 <= depth <= 1_000)); // checks provisioning_execution_bounds_result with check_provisioning_execution_bounds in sandbox_validation::sandbox_execution_validates_exact_boundaries
}

pub fn check_sandbox_header(name: &str, workspaces: u8, agents: u8, revision: u64, status: SandboxStatus, failure: Option<&u8>) {
    let checked = sandbox_header(name, workspaces, agents, revision, status, failure);
    assert(name.spec_bytes().len() > 64 ==> (checked matches Err(SandboxHeaderRefusal::Name))); // checks sandbox_header_result with check_sandbox_header in sandbox_validation::sandbox_header_keeps_error_precedence
    let ghost named = name.spec_bytes().len() <= 64
        && (exists |i: int| 0 <= i < name@.len() && !(#[trigger] name@[i]).is_whitespace());
    let ghost has_limits = 1 <= workspaces <= 16 && 1 <= agents <= 16;
    assert(named && !has_limits ==> (checked matches Err(SandboxHeaderRefusal::Limits)));
    assert(named && has_limits && revision == 0 ==> (checked matches Err(SandboxHeaderRefusal::Revision)));
    assert(named && has_limits && revision > 0 ==>
        ((checked matches Err(SandboxHeaderRefusal::Failure)) == ((status is Failed) != (failure is Some))));
}

pub fn check_sandbox_tail(status: SandboxStatus, runtime: Option<&u8>, retired: Option<&str>, purge: Option<&str>) {
    let checked = sandbox_tail(status, runtime, retired, purge);
    assert((status is Paused && runtime is Some) ==> (checked matches Err(SandboxTailRefusal::Runtime))); // checks sandbox_tail_result with check_sandbox_tail in sandbox_validation::sandbox_tail_keeps_error_precedence
    assert(!(status is Paused && runtime is Some)
        && ((status is Retired) != (retired is Some))
        ==> (checked matches Err(SandboxTailRefusal::Retirement)));
    assert(!(status is Paused && runtime is Some)
        && ((status is Retired) == (retired is Some)) && purge is Some && retired is None
        ==> (checked matches Err(SandboxTailRefusal::Purge)));
}

pub fn check_rotation_sandbox_header(sandbox: &str, owner: &str, profile: &str, revision: u32, digest: &str) {
    let valid = rotation_sandbox_header(sandbox, owner, profile, revision, digest);
    assert(revision == 0 ==> !valid); // checks rotation_sandbox_header_result with check_rotation_sandbox_header in sandbox_validation::rotation_header_requires_original_sandbox_owner_and_profile
    assert(digest.spec_bytes().len() != 64 ==> !valid);
}

}
