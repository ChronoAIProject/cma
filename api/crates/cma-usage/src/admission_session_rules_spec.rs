verus! {

pub open spec fn session_admission_rule(
    active_turn: bool,
    status: AgentStatus,
    settings: &Result<AdmissionCeilings, ()>,
    cause: AdmissionCause,
    existing_consumer: bool,
    plan: SessionAdmission<'_>,
) -> bool {
    let occupied = active_turn || status is Working || status is WaitingApproval;
    match plan {
        SessionAdmission::Allow => occupied || match settings {
            Err(()) => cause is Continuation,
            Ok(ceilings) => ceilings.active_sessions.is_none() && ceilings.owner_active_sessions.is_none(),
        },
        SessionAdmission::Refuse => !occupied && settings is Err && cause is Fresh,
        SessionAdmission::Check { ceilings, read_public_cohort } =>
            !occupied && *settings == Ok(*ceilings)
            && (ceilings.active_sessions.is_some() || ceilings.owner_active_sessions.is_some())
            && (read_public_cohort <==> ceilings.active_sessions.is_some()
                && (ceilings.existing_reserve.active_sessions matches Some(reserve) && reserve > 0)
                && !existing_consumer),
    }
}

pub open spec fn session_count_step_rule<'a>(
    limit: Option<u32>, scope: Option<&'a str>, step: SessionCount<'a>,
) -> bool {
    match step {
        SessionCount::Skip => limit is None,
        SessionCount::Refuse => limit == Some(0),
        SessionCount::Query { owner, index, limit: bound } =>
            limit == Some(bound) && bound > 0 && owner == scope
                && index@ == if scope.is_some() { "agents_owner_status_updated"@ } else { "agents_live_connections"@ },
    }
}

pub open spec fn session_count_plan_rule<'a>(
    ceilings: &AdmissionCeilings, owner: &'a str, public_cohort: bool, plan: Seq<SessionCount<'a>>,
) -> bool {
    let reserve = if public_cohort {
        match ceilings.existing_reserve.active_sessions { Some(reserve) => reserve, None => 0 }
    } else {
        0
    };
    let global = match ceilings.active_sessions {
        Some(limit) => Some(if limit >= reserve { (limit - reserve) as u32 } else { 0 }),
        None => None,
    };
    &&& plan.len() == 2
    &&& session_count_step_rule(global, None, plan[0])
    &&& session_count_step_rule(ceilings.owner_active_sessions, Some(owner), plan[1])
}

}
