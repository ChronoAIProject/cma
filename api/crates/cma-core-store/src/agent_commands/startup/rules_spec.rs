verus! {
    pub open spec fn startup_lease_rule(starts_agent: bool, recovers_worktree: bool, op_id: &str, fence: u64, usable: bool) -> bool {
        usable <==> starts_agent && (recovers_worktree || (op_id@ != ""@ && fence > 0))
    }

    pub open spec fn failed_startup_agent_rule(failed: bool, same_receipt: bool, same_hold: bool, found: bool) -> bool {
        found <==> failed && same_receipt && same_hold
    }

    pub open spec fn startup_prompt_rule(same_startup: bool, same_receipt: Option<bool>, belongs: bool) -> bool {
        belongs <==> same_startup && (same_receipt matches Some(same) ==> same)
    }

    pub open spec fn recorded_failure_rule(failed: bool, stored_fence: Option<i64>, fence: i64, same_failure: Option<bool>, recorded: bool) -> bool {
        recorded <==> failed && stored_fence == Some(fence) && (same_failure matches Some(same) ==> same)
    }

    pub open spec fn failure_step_rule(recorded: bool, prompt: WaitingPrompt, step: FailureStep) -> bool {
        let waits = prompt.pending && !prompt.fenced && prompt.queued && prompt.untouched;
        step == if recorded {
            FailureStep::Confirm
        } else if waits {
            FailureStep::Write
        } else {
            FailureStep::Refuse
        }
    }

    pub open spec fn release_step_rule(prompt: ReadyPrompt, fence: i64, step: ReleaseStep) -> bool {
        let free = prompt.agent_ready && prompt.queued && !prompt.leased;
        step == if prompt.pending && free {
            ReleaseStep::Write
        } else if !prompt.pending && prompt.released_at == Some(fence) {
            ReleaseStep::Confirm
        } else {
            ReleaseStep::Refuse
        }
    }

    pub open spec fn startup_hold_rule(hold: Option<&str>, stored: bool, key: &str, check: HoldCheck) -> bool {
        check == if hold is None && !stored {
            HoldCheck::Without
        } else if hold is Some && hold->0@ == key@ && stored {
            HoldCheck::Compare
        } else {
            HoldCheck::Refuse
        }
    }

    pub open spec fn unused_hold_rule(hold: StoredHold<'_>, agent: &str, owner: Option<&str>, result: HoldUse) -> bool {
        let same_agent = hold.agent matches Some(stored) && stored@ == agent@;
        let same_owner = hold.owner matches Some(stored) && owner matches Some(owner) && stored@ == owner@;
        result == if same_agent && owner is None {
            HoldUse::ReadOwner
        } else if same_agent && same_owner && !hold.turn && !hold.generation && !hold.certification
            && hold.valid_policy && hold.unchanged {
            HoldUse::Unused
        } else {
            HoldUse::Refuse
        }
    }
}
