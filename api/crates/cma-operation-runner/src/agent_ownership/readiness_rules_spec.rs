verus! {

pub open spec fn live_planned_stop_result(draining: bool, contained: bool, failed: bool, remaining_ns: i128, live: bool) -> bool {
    live <==> draining && !contained && !failed && remaining_ns > 0
}

pub open spec fn ended_maintenance_result(state: Lifecycle, ended: bool) -> bool {
    ended <==> state is Draining || state is Failed
}

pub open spec fn untracked_agent_result(candidate: &str, slot: Option<&str>, untracked: bool) -> bool {
    untracked <==> !(slot matches Some(held) && held@ == candidate@)
}

pub open spec fn expired_membership_result(registered_ns: Option<i128>, expired: bool) -> bool {
    expired <==> (registered_ns matches Some(remaining_ns) && remaining_ns <= 0)
}

pub open spec fn waiting_prompt_result(placed: bool, observing: bool, has_slot: bool, view_ns: Option<i128>, may: bool) -> bool {
    may <==> placed && observing && !has_slot && (view_ns matches Some(remaining_ns) && remaining_ns > 0)
}

pub open spec fn sample_age_result(elapsed_ms: u128, age: i64) -> bool {
    age == if elapsed_ms > i64::MAX { i64::MAX as int } else { elapsed_ms as int }
}

pub open spec fn local_lease_first_result(store_after_local_ns: i128, local_ns: i128, failure: Option<&HeartbeatError>, first: bool) -> bool {
    first <==> (failure matches Some(failure) && failure is Deadline) && store_after_local_ns > 0 && local_ns <= 0
}

pub open spec fn legacy_heartbeat_step_result(draining: bool, contained: bool, failed: bool, remaining_ns: i128, step: LegacyHeartbeatStep) -> bool {
    &&& (step is Extend <==> !draining && !failed && remaining_ns > 0)
    &&& (step is Stop <==> draining && !contained && !failed && remaining_ns > 0)
}

pub open spec fn view_publication_result(previous_ahead_ns: i128, draining: bool, publication: ViewPublication) -> bool {
    &&& (publication is CheckOnly <==> draining)
    &&& (publication is Suppress <==> !draining && previous_ahead_ns > 0)
}

pub open spec fn earliest_end_result(ends_ns: Seq<i128>, first: Option<usize>) -> bool {
    &&& (first is None <==> ends_ns.len() == 0)
    &&& (first matches Some(first) ==> first < ends_ns.len() && forall|i: int| 0 <= i < ends_ns.len() ==> ends_ns[first as int] <= #[trigger] ends_ns[i])
    &&& (first matches Some(first) ==> forall|i: int| 0 <= i < first ==> ends_ns[first as int] < #[trigger] ends_ns[i])
}

pub open spec fn same_members(confirmed: Seq<&str>, eligible: Seq<&str>) -> bool {
    confirmed.len() == eligible.len() && forall|i: int| 0 <= i < eligible.len() ==> #[trigger] confirmed[i]@ == eligible[i]@
}

pub open spec fn routing_change_result(live: bool, confirmed: Option<&[&str]>, eligible: &[&str], changed: bool) -> bool {
    &&& (!live ==> !changed)
    &&& (live && confirmed is None ==> changed)
    &&& (live && confirmed is Some ==> (changed <==> !same_members(confirmed->Some_0@, eligible@)))
}

pub open spec fn renewal_member_result(failed: bool, remaining_ns: i128, draining: bool, contained: bool, obsolete: bool, state: RenewalMemberState) -> bool {
    &&& (state is Unavailable <==> failed || remaining_ns <= 0)
    &&& (!failed && remaining_ns > 0 && draining ==> state == RenewalMemberState::Draining { planned_legacy_stop: !contained, obsolete })
    &&& (!failed && remaining_ns > 0 && !draining ==> state == RenewalMemberState::Serving { obsolete })
}

pub open spec fn grant_view_result(serving: bool, confirmed_ns: Option<u128>, minimum_ns: u128, view: GrantView) -> bool {
    &&& (view is Refuse <==> !serving)
    &&& (view is Reuse <==> serving && (confirmed_ns matches Some(remaining_ns) && remaining_ns > minimum_ns))
}

pub open spec fn final_view_read_result(member_renewed: Option<bool>, may: bool) -> bool {
    may <==> member_renewed != Some(false)
}

pub open spec fn known_deadline_result(until_ns: Option<i128>, ahead: bool) -> bool {
    ahead <==> (until_ns matches Some(remaining_ns) && remaining_ns > 0)
}

pub open spec fn tracked_claim_result(owner: &str, member: &str, serving: bool, may: bool) -> bool {
    may <==> owner@ == member@ && serving
}

pub open spec fn lifecycle_reply_result(submitted: bool, seen: bool, reply: LifecycleReply) -> bool {
    &&& (reply is Unsubmitted <==> !submitted)
    &&& (reply is First <==> submitted && !seen)
}

pub open spec fn lifecycle_publication_result(same_registration: bool, same_claim: bool, replied: bool, publication: LifecyclePublication) -> bool {
    &&& (publication is Confirm <==> same_registration && same_claim && replied)
    &&& (publication is Withdraw <==> same_registration && same_claim && !replied)
}

pub open spec fn heartbeat_answer_result<Sample>(answer: Option<Result<Sample, HeartbeatError>>, end: Result<Sample, HeartbeatError>) -> bool {
    end == match answer { Some(answer) => answer, None => Err::<Sample, HeartbeatError>(HeartbeatError::Deadline) }
}

pub open spec fn heartbeat_refused_as_result(error: HeartbeatError, message: String, refusal: OwnershipError) -> bool {
    refusal == match error { HeartbeatError::Deadline => OwnershipError::Unavailable(message), HeartbeatError::Store(error) => error }
}

}
