verus! {
    pub open spec fn pinned_binding_rule(pinned: Option<Option<u64>>, current: Option<u64>, external_event: bool, checks_sender: bool, holds: bool) -> bool {
        holds <==> match pinned {
            None => true,
            Some(Some(revision)) => current == Some(revision),
            Some(None) => !(current is Some && external_event && checks_sender),
        }
    }

    pub open spec fn task_refused_rule(answers: bool, may_answer: bool, task_allowed: bool, refused: bool) -> bool {
        !refused <==> task_allowed && (answers ==> may_answer)
    }

    pub open spec fn first_lookup_rule(needs_money: bool, refused: bool, asked: bool, lookup: FirstLookup) -> bool {
        match lookup {
            FirstLookup::AnyInterface => needs_money || refused,
            FirstLookup::SameInterface => asked && !needs_money && !refused,
            FirstLookup::Skip => !asked && !needs_money && !refused,
        }
    }

    pub open spec fn may_refresh_rule(refresh: Refresh, attempt: usize, attempts: usize, may: bool) -> bool {
        may <==> !(refresh is Disabled) && attempt + 1 < attempts
    }

    pub open spec fn repeats_admission_rule(end: StoreEnd, may_refresh: bool, repeats: bool) -> bool {
        repeats <==> end is KnownAborted && may_refresh
    }

    pub open spec fn recovers_receipt_rule(pinned: Option<Option<u64>>, binding: Option<u64>, interface: Interface, work: Work, recovers: bool) -> bool {
        recovers <==> interface is Api && work is Message && pinned is None && binding is None
    }

    pub open spec fn conflict_recovery_rule(end: StoreEnd, recovery: Recovery) -> bool {
        match recovery {
            Recovery::Uncertain => end is Unavailable,
            Recovery::Stale => end is Conflict || end is KnownAborted,
            Recovery::Keep => end is Created || end is Existing || end is Undecided || end is Refused,
        }
    }

    pub open spec fn recovered_receipt_rule(recovery: Recovery, state: WorkState, answers: bool) -> bool {
        answers <==> recovery is Uncertain || (recovery is Stale && state is Ended)
    }

    pub open spec fn same_owner_rule(left: Owner<'_>, right: Owner<'_>, same: bool) -> bool {
        same <==> left.subject@ == right.subject@ && left.person == right.person
    }

    pub open spec fn same_optional_text(left: Option<&str>, right: Option<&str>) -> bool {
        match (left, right) {
            (Some(left), Some(right)) => left@ == right@,
            (None, None) => true,
            _ => false,
        }
    }

    pub open spec fn same_authority_rule(left: Authority<'_>, right: Authority<'_>, same: bool) -> bool {
        same <==> {
            &&& left.id@ == right.id@
            &&& left.policy_revision == right.policy_revision
            &&& left.grant_revision == right.grant_revision
            &&& same_optional_text(left.replay_principal, right.replay_principal)
        }
    }

    pub open spec fn same_policy_rule(left: Policy<'_>, right: Policy<'_>, same: bool) -> bool {
        same <==> {
            &&& left.sandbox@ == right.sandbox@
            &&& left.sandbox_created_at@ == right.sandbox_created_at@
            &&& left.revision == right.revision
        }
    }

    pub open spec fn changed_observation_rule(expected: Observation<'_>, fresh: Observation<'_>, refusal: Option<RefreshRefusal>) -> bool {
        let scope = fresh.scope@ == expected.scope@ && same_owner_rule(fresh.owner, expected.owner, true);
        let authority = same_authority_rule(fresh.authority, expected.authority, true);
        let policy = same_policy_rule(fresh.policy, expected.policy, true);
        match refusal {
            None => scope && authority && policy,
            Some(RefreshRefusal::Scope) => !scope,
            Some(RefreshRefusal::Authorization) => scope && !authority,
            Some(RefreshRefusal::Policy) => scope && authority && !policy,
            Some(RefreshRefusal::Target) => false,
        }
    }

    pub open spec fn changed_target_rule(changed_fields: usize, refusal: Option<RefreshRefusal>) -> bool {
        refusal == (if changed_fields == 0 { None } else { Some(RefreshRefusal::Target) })
    }

    pub open spec fn refresh_decision_rule(refusal: Option<RefreshRefusal>, binding: Option<u64>, decision: RefreshDecision) -> bool {
        match decision {
            RefreshDecision::Retry => refusal is None,
            RefreshDecision::RecoverTerminal => refusal is Some && refusal != Some(RefreshRefusal::Scope) && binding is None,
            RefreshDecision::Conflict => refusal == Some(RefreshRefusal::Scope) || (refusal is Some && binding is Some),
        }
    }

    pub open spec fn direct_supported_rule(needs_credit: bool, folds_claim: bool, direct_access: bool, supported: bool) -> bool {
        supported <==> folds_claim && direct_access && !needs_credit
    }

    pub open spec fn direct_caller_rule(request: Direct<'_>, direct: bool) -> bool {
        direct <==> {
            &&& request.work is Answer ==> request.answered_by_person
            &&& request.caller is Human || request.caller is Api
            &&& request.actor matches Some(actor) && actor@ == request.subject@
            &&& request.may_use_sandboxes
            &&& !(request.credential is Binding) && !(request.credential is RequestBoundRead)
            &&& request.credential_left != Some(0u128)
            &&& request.expected_revision is None && request.requested_model is None
        }
    }

    pub open spec fn direct_command_rule(key: &str, expected: &str, needs_money: bool, consents: bool, predecessor: Predecessor, direct: bool) -> bool {
        direct <==> key@ == expected@ && predecessor is Absent && !needs_money && !consents
    }

    pub open spec fn own_command_rule(saved: &str, named: &str, own: bool) -> bool {
        own <==> saved@ == named@
    }

    pub open spec fn new_stop_rule(work: Work, named: &str, saved: &str, created: bool) -> bool {
        created <==> work is Interrupt && saved@ == named@
    }

    pub open spec fn wakes_worker_rule(ready: bool, current: bool, wakes: bool) -> bool {
        wakes <==> current && ready
    }
}
