verus! {

pub open spec fn reading_cohort_rule(ready: bool, count: usize, least: usize, most: usize, admitted: bool) -> bool {
    admitted <==> ready && least <= count <= most
}

pub open spec fn reading_retained_rule(stored: &str, asked: &str, expires: i64, now: i64, custody: RetainedCustody) -> bool {
    if stored@ != asked@ {
        custody == RetainedCustody::Other
    } else if now < expires {
        custody == RetainedCustody::Live
    } else {
        custody == RetainedCustody::Ended
    }
}

pub open spec fn reading_renewal_rule(acquires: bool, due: bool, renews: bool) -> bool {
    renews <==> acquires && due
}

pub open spec fn reading_route_rule(acquires: bool, seen: RouteSeen, step: RouteStep) -> bool {
    if !acquires {
        step == RouteStep::Answer
    } else {
        match seen {
            RouteSeen::NoLiveCustody => step == RouteStep::Acquire,
            RouteSeen::MemberMissing => step == RouteStep::Replace,
            RouteSeen::Served => step == RouteStep::Answer,
            RouteSeen::Refused => step == RouteStep::Answer,
        }
    }
}

pub open spec fn reading_member_rule<T>(native: Option<T>, preferred: Option<T>, member: Option<T>) -> bool {
    match native {
        Some(owner) => member == Some(owner),
        None => member == preferred,
    }
}

pub open spec fn reading_incarnation_rule(stored: Option<&str>, asked: &str, same: bool) -> bool {
    match stored {
        Some(stored) => same == (stored@ == asked@),
        None => !same,
    }
}

pub open spec fn reading_snapshot_agent_rule(asked: &str, answer: Result<Option<&str>, ()>, paired: bool) -> bool {
    paired <==> (answer matches Ok(agent) ==> agent matches Some(id) && id@ == asked@)
}

pub open spec fn one_token(left: TokenFacts, right: TokenFacts) -> bool {
    &&& left.agent@ == right.agent@
    &&& left.created_at@ == right.created_at@
    &&& left.instance@ == right.instance@
    &&& left.epoch == right.epoch
}

pub open spec fn reading_token_rule(left: TokenFacts, right: TokenFacts, same: bool) -> bool {
    same <==> one_token(left, right)
}

pub open spec fn reading_reselected_rule(previous: Option<TokenFacts>, current: TokenFacts, reselected: bool) -> bool {
    match previous {
        Some(previous) => reselected == !one_token(previous, current),
        None => !reselected,
    }
}

pub open spec fn reading_own_rule(tokens: &[TokenFacts], own: &str, owned: bool) -> bool {
    owned <==> forall |i: int| 0 <= i < tokens@.len() ==> (#[trigger] tokens@[i]).instance@ == own@
}

pub open spec fn reading_position_rule(names: &[String], name: &str, position: Option<usize>) -> bool {
    match position {
        Some(index) => index < names@.len() && names@[index as int]@ == name@
            && forall |i: int| 0 <= i < index ==> (#[trigger] names@[i])@ != name@,
        None => forall |i: int| 0 <= i < names@.len() ==> (#[trigger] names@[i])@ != name@,
    }
}

pub open spec fn reading_claimed_rule(stored: Option<CustodyFacts>, asked: TokenFacts, round: &str, claimed: bool) -> bool {
    match stored {
        Some(stored) => claimed == (stored.round@ == round@ && one_token(stored.token, asked) && stored.now < stored.expires),
        None => !claimed,
    }
}

pub open spec fn reading_complete_rule(asked: usize, answered: usize, complete: bool) -> bool {
    complete <==> asked == answered
}

pub open spec fn custody_left(stored: CustodyFacts) -> int {
    let left = stored.expires - stored.now;
    if left < 0 { 0 } else if left > i64::MAX { i64::MAX as int } else { left }
}

pub open spec fn reading_refresh_rule(stored: Option<CustodyFacts>, round: &str, answered: bool, step: RefreshStep) -> bool {
    match stored {
        None => step == RefreshStep::Expired,
        Some(stored) => if stored.round@ != round@ {
            step == RefreshStep::Kept(custody_left(stored) as u64)
        } else if answered {
            step == RefreshStep::Read(custody_left(stored) as u64)
        } else {
            step == RefreshStep::Missing
        },
    }
}

pub open spec fn reading_current_rule(stored: Option<TokenFacts>, asked: TokenFacts, own: &str, current: bool) -> bool {
    match stored {
        Some(stored) => current == (asked.instance@ == own@ && one_token(stored, asked)),
        None => !current,
    }
}

pub open spec fn reading_budget_rule(read: usize, next: usize, budget: usize, total: Option<usize>) -> bool {
    if read + next <= budget {
        total == Some((read + next) as usize)
    } else {
        total is None
    }
}

pub open spec fn moved_custody_rule(asked: &[String], agent: &str, own: &str, stored: Option<&str>, expires: Option<i64>, now: Option<i64>, moved: bool) -> bool {
    moved <==> {
        &&& exists |i: int| 0 <= i < asked@.len() && #[trigger] asked@[i]@ == agent@
        &&& stored matches Some(member) && member@.len() > 0 && member@ != own@
        &&& expires matches Some(end)
        &&& now matches Some(clock) && end > clock
    }
}

pub open spec fn observation_refresh_guard_rule(round: i64, guard: Option<RefreshGuard>) -> bool {
    match guard {
        None => round <= 0,
        Some(guard) => round > 0 && guard.round == round
            && guard.expiry@ == "$expires_at"@ && guard.refresh@ == "$next_refresh_at"@,
    }
}

} // verus!
