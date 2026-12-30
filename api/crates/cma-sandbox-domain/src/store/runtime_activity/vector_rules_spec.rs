use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn row_scalar_allowed(scalar: char) -> bool {
    32 <= scalar as u32 <= 126 || 160 <= scalar as u32
}

pub open spec fn activity_row_rule(id: &str, revision: Option<u64>, result: bool) -> bool {
    result == (0 < id.spec_bytes().len() <= 512
        && revision != Some(0)
        && forall|i: int| 0 <= i < id@.len() ==> row_scalar_allowed(#[trigger] id@[i]))
}

pub open spec fn activity_sandbox_row_rule(
    sandbox: &str, recorded: &str, revision: Option<u64>, sequence: Option<u64>, result: bool,
) -> bool {
    result == ((recorded@, true, true) == (sandbox@, revision is Some, sequence is Some))
}

pub open spec fn activity_agent_member_rule(agents: &[&str], id: &str, result: bool) -> bool {
    result == (exists|i: int| 0 <= i < agents@.len() && (#[trigger] agents@[i])@ == id@)
}

pub open spec fn activity_log_rule(
    revision: Option<u64>, sequence: Option<u64>, rows: usize, first: Option<Option<u64>>, result: bool,
) -> bool {
    result == (revision is Some && sequence is Some
        && ((rows, first) == (1usize, Some(sequence))
            || (sequence == Some(0) && (rows, first) == (0usize, None))))
}

}
