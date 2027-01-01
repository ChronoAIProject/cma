verus! {
    pub open spec fn opens_response_rule(work: Work, opens: bool) -> bool {
        opens <==> work is Message
    }

    pub open spec fn queue_seconds_rule(work: Work, binding: Option<u32>, ordinary: u64, seconds: u64) -> bool {
        seconds == (if work is Message && binding is Some { binding->0 as u64 } else { ordinary })
    }

    pub open spec fn reserved_revision_rule(asked: Option<u64>, observed: u64, revision: u64) -> bool {
        revision == (if asked is Some { asked->0 } else { observed })
    }

    pub open spec fn fences_custody_rule(paid: bool, confirmed: bool, again: bool) -> bool {
        !again <==> confirmed && !paid
    }

    pub open spec fn unpaid_refusal_rule(needs_money: bool, admitted: bool, refused: bool) -> bool {
        !refused <==> admitted || !needs_money
    }

    pub open spec fn last_edit_rule(attempt: usize, attempts: usize, last: bool) -> bool {
        !last <==> attempt < attempts
    }

    pub open spec fn same_edit_scope_rule(first: EditScope<'_>, fresh: EditScope<'_>, same: bool) -> bool {
        same <==> {
            &&& first.agent_created_at@ == fresh.agent_created_at@
            &&& first.workspace@ == fresh.workspace@
            &&& super::reading_rules::same_given_text(first.workspace_created_at, fresh.workspace_created_at)
            &&& first.worktree@ == fresh.worktree@
            &&& first.runtime_generation == fresh.runtime_generation
            &&& super::reading_rules::same_actor_rule(first.actor, fresh.actor, true)
            &&& super::admission_rules::same_owner_rule(first.owner, fresh.owner, true)
            &&& super::admission_rules::same_authority_rule(first.authority, fresh.authority, true)
            &&& super::admission_rules::same_policy_rule(first.policy, fresh.policy, true)
        }
    }

    pub open spec fn cancels_first_message_rule(message: Option<FirstMessage<'_>>, command: &str, response: &str, first: bool) -> bool {
        first <==> (message matches Some(message) && {
            &&& message.waits
            &&& message.command@ == command@
            &&& (message.response matches Some(named) && named@ == response@)
        })
    }

    pub open spec fn cancels_at_once_rule(first_message: bool, owned_agent: Option<&str>, agent: &str, at_once: bool) -> bool {
        at_once <==> (first_message ==> (owned_agent matches Some(owned) && owned@ == agent@))
    }

    pub open spec fn source_ended_rule(source_end: u128, now: u128, ended: bool) -> bool {
        !ended <==> now < source_end
    }

    pub open spec fn continuation_end_rule(source_end: u64, admitted: u64, end: u64) -> bool {
        &&& end <= source_end
        &&& end <= admitted + 86_400
        &&& end == source_end || end == admitted + 86_400
    }
}
