verus! {

pub open spec fn recovery_operation_byte(byte: u8) -> bool {
    65 <= byte <= 90 || 97 <= byte <= 122 || 48 <= byte <= 57 || byte == 95 || byte == 45
}

pub open spec fn recovery_operation_result(value: &[u8], valid: bool) -> bool {
    valid <==> 1 <= value@.len() <= 128
        && (forall |index: int| 0 <= index < value@.len() ==> recovery_operation_byte(#[trigger] value@[index]))
}

pub open spec fn numbered_checkout_evidence(class: &str, detail: &[u8]) -> bool {
    let prefix = b"agent_worktree_checkout_retained: "@;
    let has_prefix = detail@.len() >= prefix.len()
        && (forall |i: int| 0 <= i < prefix.len() ==> #[trigger] detail@[i] == prefix[i]);
    class@ == "agent_runtime_rejected"@ && has_prefix
}

pub open spec fn recovery_numbered_failure_result(class: &str, detail: &[u8], valid: bool) -> bool {
    valid <==> numbered_checkout_evidence(class, detail)
}

pub open spec fn recovery_indeterminate_failure_result(class: &str, detail: &[u8], valid: bool) -> bool {
    let prefix = b"runtime_mutation_outcome_unknown: "@;
    let old = prefix.is_prefix_of(detail@);
    valid <==> (class@ == "agent_runtime_rejected"@ && old)
        || numbered_checkout_evidence(class, detail)
}

pub open spec fn recovery_original_result(
    agent: RecoveryAgent<'_>, original: RecoveryOriginal<'_>, admitted: Option<u64>, requester: &str, valid: bool,
) -> bool {
    valid <==> admitted is Some
        && requester@.len() > 0
        && original.workspace@ == agent.workspace@
        && original.sandbox@ == agent.sandbox@
        && original.owner@ == agent.owner@
        && (original.agent matches Some(id) && id@ == agent.id@)
        && original.status is Failed
        && original.revision > 0
        && original.branch@ == "cma/"@ + original.name@
        && original.base@.len() > 0
}

pub open spec fn recovery_counters_result(
    agent: RecoveryAgent<'_>, revision: u64, log_sequence: u64, next_fence: u64, current: RecoveryLink<'_>, valid: bool,
) -> bool {
    valid <==> 0 < revision < agent.revision
        && log_sequence <= agent.log_sequence
        && 0 < next_fence < agent.next_fence
        && current.successor@ != current.original@
}

pub open spec fn recovery_workspace_result(path: &[u8], home: &[u8], name: &[u8], result: Option<(usize, usize)>) -> bool {
    let directory = b"/.worktrees/"@;
    let name_at = path@.len() - name@.len();
    let workspace_end = name_at - directory.len();
    let exact = workspace_end > home@.len()
        && home@.is_prefix_of(path@)
        && name@.is_suffix_of(path@)
        && directory.is_suffix_of(path@.take(name_at));
    &&& (result is Some <==> exact)
    &&& (result matches Some((start, end)) ==> start == home@.len() && end == workspace_end)
}

pub open spec fn recovery_receipt_operation_result(operation: &str, workspace: &str, name: &str, valid: bool) -> bool {
    valid <==> operation@ == "worktree:"@ + workspace@ + ":"@ + name@ + ":add:v1"@
}

pub open spec fn recovery_distinct_result(prior: RecoveryLink<'_>, current: RecoveryLink<'_>, valid: bool) -> bool {
    valid <==> prior.operation@ != current.operation@
        && prior.original@ != current.original@
        && prior.original@ != current.successor@
}

pub open spec fn recovery_edges_result(
    index: usize, count: usize, current: RecoveryLink<'_>, predecessor: Option<&str>, final_worktree: &str, valid: bool,
) -> bool {
    valid <==> index < count
        && (index == 0 || (predecessor matches Some(previous) && previous@ == current.original@))
        && (index + 1 != count || current.successor@ == final_worktree@)
}

#[verifier::prophetic]
pub open spec fn recovery_prefix_matches<'a, T, F: Fn(&'a T) -> bool>(
    prior: &'a [T], compare: F, end: int,
) -> bool {
    forall |index: int| 0 <= index < end ==> #[trigger] compare.ensures((&prior@[index],), true)
}

#[verifier::prophetic]
pub open spec fn recovery_prefix_answers<'a, T, F: Fn(&'a T) -> bool>(prior: &'a [T], compare: F) -> bool {
    forall |index: int| 0 <= index < prior@.len() && recovery_prefix_matches(prior, compare, index) ==> {
        &&& #[trigger] compare.requires((&prior@[index],))
        &&& forall |first: bool, second: bool|
            #[trigger] compare.ensures((&prior@[index],), first)
            && #[trigger] compare.ensures((&prior@[index],), second) ==> first == second
    }
}

#[verifier::prophetic]
pub open spec fn recovery_prefix_result<'a, T, F: Fn(&'a T) -> bool>(prior: &'a [T], compare: F, valid: bool) -> bool {
    valid <==> recovery_prefix_matches(prior, compare, prior@.len() as int)
}

#[verifier::prophetic]
pub open spec fn recovery_archive_prefix<'a, T, F: Fn(usize, &'a T) -> bool>(
    attempts: &'a [T], validate: F, end: usize,
) -> bool {
    forall |index: usize| index < end ==> #[trigger] validate.ensures((index, &attempts@[index as int]), true)
}

#[verifier::prophetic]
pub open spec fn recovery_archive_answers<'a, T, F: Fn(usize, &'a T) -> bool>(attempts: &'a [T], validate: F) -> bool {
    forall |index: usize| index < attempts@.len() <= 64
        && recovery_archive_prefix(attempts, validate, index) ==> {
        &&& #[trigger] validate.requires((index, &attempts@[index as int]))
        &&& forall |first: bool, second: bool|
            #[trigger] validate.ensures((index, &attempts@[index as int]), first)
            && #[trigger] validate.ensures((index, &attempts@[index as int]), second) ==> first == second
    }
}

#[verifier::prophetic]
pub open spec fn recovery_archive_result<'a, T, F: Fn(usize, &'a T) -> bool>(
    attempts: &'a [T], validate: F, result: Result<(), SandboxModelError>,
) -> bool {
    let accepted = attempts@.len() <= 64 && recovery_archive_prefix(attempts, validate, attempts@.len() as usize);
    &&& (result is Ok <==> accepted)
    &&& (result is Err ==> result->Err_0 == SandboxModelError::InvalidValue { field: "agent.work.worktree_recoveries" })
}

}
