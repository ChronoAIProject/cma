verus! {

pub open spec fn reuse_mode_rule(requested: bool, origin: ReuseOrigin, mode: Option<ReuseMode>) -> bool {
    match mode {
        Some(ReuseMode::Requested) => requested,
        Some(ReuseMode::Prepared) => !requested && origin is Trigger,
        Some(ReuseMode::Filled) => !requested && origin is Profile,
        None => !requested && origin is Other,
    }
}

pub open spec fn reuse_unused_rule(mode: ReuseMode, unused: bool) -> bool {
    unused <==> mode is Prepared
}

pub open spec fn reuse_used_rule(mode: ReuseMode, used: bool, turned_away: bool) -> bool {
    turned_away <==> mode is Prepared && used
}

pub open spec fn reuse_message_rule(status: AgentStatus, attaches: bool, step: MessageStep) -> bool {
    &&& step.settles <==> status is Ready
    &&& step.keeps <==> attaches
}

pub open spec fn reuse_parents_rule(mode: ReuseMode, advances: bool) -> bool {
    advances <==> !(mode is Filled)
}

pub open spec fn reuse_binding_needed_rule(mode: ReuseMode, published: bool, binds: bool) -> bool {
    !binds <==> mode is Filled && !published
}

pub open spec fn reuse_binding_version_rule(published: bool, version: i64) -> bool {
    version == if published { 2i64 } else { 1i64 }
}

pub open spec fn reuse_report_rule<R>(recorded: Option<R>, report: ReuseReport<R>) -> bool {
    match report {
        ReuseReport::Published(kept) => recorded == Some(kept),
        ReuseReport::Standing => recorded is None,
    }
}

pub open spec fn reuse_candidate_rule(mode: ReuseMode, terms: CandidateTerms) -> bool {
    &&& terms.running <==> !(mode is Filled)
    &&& terms.silent <==> mode is Prepared
    &&& match mode {
        ReuseMode::Requested => terms.origin is Any && terms.preparation is Unasked,
        ReuseMode::Prepared => terms.origin is Profile && terms.preparation is Warm,
        ReuseMode::Filled => terms.origin is Trigger && terms.preparation is WarmOrPlaced,
    }
}

pub open spec fn reuse_origin_name_rule(origin: CandidateOrigin, name: Option<&'static str>) -> bool {
    match origin {
        CandidateOrigin::Any => name is None,
        CandidateOrigin::Profile => name is Some && name->Some_0@ == "workspace_profile"@,
        CandidateOrigin::Trigger => name is Some && name->Some_0@ == "trigger"@,
    }
}

} // verus!
