use cma_types::resource_access::{digest_rule, has_non_whitespace};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn provisioning_execution_bounds_result(
    command: u64, total: u64, depth: u32, valid: bool,
) -> bool {
    valid <==> (1 <= command <= 600 && command <= total <= 1_800 && 1 <= depth <= 1_000)
}

pub open spec fn sandbox_header_result<F>(
    name: &str, max_workspaces: u8, max_agents: u8, revision: u64, status: SandboxStatus,
    failure: Option<&F>, result: Result<(), SandboxHeaderRefusal>,
) -> bool {
    let name_valid = name.spec_bytes().len() <= 64
        && (exists |i: int| 0 <= i < name@.len() && !(#[trigger] name@[i]).is_whitespace());
    let limits_valid = 1 <= max_workspaces <= 16 && 1 <= max_agents <= 16;
    let failure_valid = (status is Failed) == (failure is Some);
    &&& ((result matches Err(SandboxHeaderRefusal::Name)) <==> !name_valid)
    &&& ((result matches Err(SandboxHeaderRefusal::Limits)) <==> name_valid && !limits_valid)
    &&& ((result matches Err(SandboxHeaderRefusal::Revision)) <==> name_valid && limits_valid && revision == 0)
    &&& ((result matches Err(SandboxHeaderRefusal::Failure)) <==>
        name_valid && limits_valid && revision != 0 && !failure_valid)
    &&& (result is Ok <==> name_valid && limits_valid && revision != 0 && failure_valid)
}

pub open spec fn sandbox_tail_result<R>(
    status: SandboxStatus, runtime: Option<&R>, retired: Option<&str>, purge: Option<&str>,
    result: Result<(), SandboxTailRefusal>,
) -> bool {
    let runtime_valid = !(status is Paused && runtime is Some);
    let retirement_valid = (status is Retired) == (retired is Some);
    let purge_valid = purge is None || retired is Some;
    &&& ((result matches Err(SandboxTailRefusal::Runtime)) <==> !runtime_valid)
    &&& ((result matches Err(SandboxTailRefusal::Retirement)) <==> runtime_valid && !retirement_valid)
    &&& ((result matches Err(SandboxTailRefusal::Purge)) <==>
        runtime_valid && retirement_valid && !purge_valid)
    &&& (result is Ok <==> runtime_valid && retirement_valid && purge_valid)
}

pub open spec fn rotation_sandbox_header_result(
    sandbox: &str, owner: &str, profile: &str, revision: u32, digest: &str, valid: bool,
) -> bool {
    valid <==> has_non_whitespace(sandbox@) && has_non_whitespace(owner@)
        && has_non_whitespace(profile@) && revision > 0 && digest_rule(digest.spec_bytes())
}

}
