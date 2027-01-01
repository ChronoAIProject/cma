use cma_types::resource_access::has_non_whitespace;

verus! {

pub open spec fn agent_work_authority_rule(
    holder: Seq<char>, fence: u64, result: &Result<AgentWorkAuthority, AgentOperationError>,
) -> bool {
    let valid = has_non_whitespace(holder) && fence > 0;
    match result {
        Ok(authority) => valid && authority.holder@ == holder && authority.fence == fence,
        Err(AgentOperationError::InvalidRequest(message)) =>
            !valid && message@ == "agent work authority is invalid"@,
        _ => false,
    }
}

}
