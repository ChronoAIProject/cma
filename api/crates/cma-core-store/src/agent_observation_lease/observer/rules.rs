//! Decide which read custody answers a read, which one is refreshed and what may be released.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The compared fields of one observation token.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct TokenFacts<'a> {
    pub agent: &'a str,
    pub created_at: &'a str,
    pub instance: &'a str,
    pub epoch: u64,
}

/// The compared fields of one stored custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CustodyFacts<'a> {
    pub token: TokenFacts<'a>,
    /// The refresh that last claimed it.
    pub round: &'a str,
    pub expires: i64,
    /// The time of the server at the read.
    pub now: i64,
}

// Rule — A process serves reads only as a confirmed member, and only for a cohort within the limits.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures reading_cohort_rule(ready, count, least, most, admitted)))]
pub fn cohort_admitted(ready: bool, count: usize, least: usize, most: usize) -> bool {
    ready && least <= count && count <= most
}

/// What the stored custody of the Agent is to this read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetainedCustody {
    /// It belongs to another incarnation of the Agent.
    Other,
    Ended,
    Live,
}

// Rule — Another incarnation comes first. The custody lives while its end is after the time of the membership.
#[cfg_attr(verus_keep_ghost, verus_spec(custody => ensures reading_retained_rule(stored, asked, expires, now, custody)))]
pub fn retained_custody(stored: &str, asked: &str, expires: i64, now: i64) -> RetainedCustody {
    if stored != asked {
        RetainedCustody::Other
    } else if expires > now {
        RetainedCustody::Live
    } else {
        RetainedCustody::Ended
    }
}

// Rule — Only a read that may acquire renews a custody near its end.
#[cfg_attr(verus_keep_ghost, verus_spec(renews => ensures reading_renewal_rule(acquires, due, renews)))]
pub fn renews_first(acquires: bool, due: bool) -> bool {
    acquires && due
}

/// The answer of the retained custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RouteSeen {
    NoLiveCustody,
    Served,
    MemberMissing,
    Refused,
}

/// What follows from it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RouteStep {
    /// Give this answer; without a live custody the member is unavailable.
    Answer,
    Acquire,
    /// Acquire in place of the live custody whose member is missing.
    Replace,
}

// Rule — Acquire only for a read that may, and only without a live custody or without its member.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures reading_route_rule(acquires, seen, step)))]
pub fn route_step(acquires: bool, seen: RouteSeen) -> RouteStep {
    match seen {
        RouteSeen::NoLiveCustody if acquires => RouteStep::Acquire,
        RouteSeen::MemberMissing if acquires => RouteStep::Replace,
        _ => RouteStep::Answer,
    }
}

// Rule — The member of the native owner reads the Agent; the preferred member reads it only without one.
#[cfg_attr(verus_keep_ghost, verus_spec(member => ensures reading_member_rule(native, preferred, member)))]
pub fn reading_member<T>(native: Option<T>, preferred: Option<T>) -> Option<T> {
    match native {
        Some(member) => Some(member),
        None => preferred,
    }
}

// Rule — An Agent is the asked one only when it is stored and was created at the asked time.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures reading_incarnation_rule(stored, asked, same)))]
pub fn same_incarnation(stored: Option<&str>, asked: &str) -> bool {
    match stored {
        Some(stored) => stored == asked,
        None => false,
    }
}

// Rule — Two tokens are one only when all four fields are equal.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures reading_token_rule(left, right, same)))]
pub fn same_token(left: TokenFacts<'_>, right: TokenFacts<'_>) -> bool {
    left.agent == right.agent
        && left.created_at == right.created_at
        && left.instance == right.instance
        && left.epoch == right.epoch
}

// Rule — A read was selected again only when it replaced a custody by another one.
#[cfg_attr(verus_keep_ghost, verus_spec(reselected => ensures reading_reselected_rule(previous, current, reselected)))]
pub fn custody_reselected(previous: Option<TokenFacts<'_>>, current: TokenFacts<'_>) -> bool {
    match previous {
        Some(previous) => !same_token(previous, current),
        None => false,
    }
}

// Rule — A reader refreshes a cohort only when every token names it.
#[cfg_attr(verus_keep_ghost, verus_spec(owned => ensures reading_own_rule(tokens, own, owned)))]
pub fn own_cohort(tokens: &[TokenFacts<'_>], own: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= tokens@.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] tokens@[i]).instance@ == own@,
        decreases tokens@.len() - index,
    ))]
    while index < tokens.len() {
        if tokens[index].instance != own {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A name is found at its first position, or at none when no entry equals it.
#[cfg_attr(verus_keep_ghost, verus_spec(position => ensures reading_position_rule(names, name, position)))]
pub fn listed_at(names: &[String], name: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= names@.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] names@[i])@ != name@,
        decreases names@.len() - index,
    ))]
    while index < names.len() {
        if names[index].as_str() == name {
            return Some(index);
        }
        index += 1;
    }
    None
}

// Rule — A refresh reads an Agent only under its own live custody, claimed by this very round.
#[cfg_attr(verus_keep_ghost, verus_spec(claimed => ensures reading_claimed_rule(stored, asked, round, claimed)))]
pub fn claimed_custody(
    stored: Option<CustodyFacts<'_>>,
    asked: TokenFacts<'_>,
    round: &str,
) -> bool {
    match stored {
        Some(stored) => {
            stored.round == round && same_token(stored.token, asked) && stored.expires > stored.now
        }
        None => false,
    }
}

// Rule — The access reader has to answer for every asked Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures reading_complete_rule(asked, answered, complete)))]
pub fn complete_cohort(asked: usize, answered: usize) -> bool {
    asked == answered
}

// Rule — Each successful snapshot must name the Agent that was requested. A reader error stays with its request.
#[cfg_attr(verus_keep_ghost, verus_spec(paired => ensures reading_snapshot_agent_rule(asked, answer, paired)))]
pub fn snapshot_answers_agent(asked: &str, answer: Result<Option<&str>, ()>) -> bool {
    match answer {
        Ok(Some(agent)) => agent == asked,
        Ok(None) => false,
        Err(()) => true,
    }
}

/// The answer to one token of a refresh, with the milliseconds that its custody still lasts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RefreshStep {
    /// This reader has no custody any more.
    Expired,
    /// This round claimed the custody, but the Agent was not read.
    Missing,
    /// Another refresh claimed it, and its next read is not due yet.
    Kept(u64),
    Read(u64),
}

// Rule — A token without custody has expired. A custody of this round needs its snapshot, any other one is only kept; neither lasts beyond its stored end.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures reading_refresh_rule(stored, round, answered, step)))]
pub fn refresh_step(stored: Option<CustodyFacts<'_>>, round: &str, answered: bool) -> RefreshStep {
    let Some(stored) = stored else {
        return RefreshStep::Expired;
    };
    let left = stored.expires as i128 - stored.now as i128;
    let left = if left <= 0 {
        0
    } else if left > i64::MAX as i128 {
        i64::MAX as u64
    } else {
        left as u64
    };
    if stored.round != round {
        RefreshStep::Kept(left)
    } else if answered {
        RefreshStep::Read(left)
    } else {
        RefreshStep::Missing
    }
}

// Rule — A reader releases an Agent only under its own custody that is stored unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures reading_current_rule(stored, asked, own, current)))]
pub fn custody_current(stored: Option<TokenFacts<'_>>, asked: TokenFacts<'_>, own: &str) -> bool {
    match stored {
        Some(stored) => asked.instance == own && same_token(stored, asked),
        None => false,
    }
}

// Rule — A read ends as soon as its rows are larger than the budget.
#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures reading_budget_rule(read, next, budget, total)))]
pub fn bytes_within(read: usize, next: usize, budget: usize) -> Option<usize> {
    if read <= budget && next <= budget - read {
        Some(read + next)
    } else {
        None
    }
}

// Rule — A requested Agent has moved only when a different named member holds live custody at the observed server time.
#[cfg_attr(verus_keep_ghost, verus_spec(moved => ensures moved_custody_rule(asked, agent, own, stored, expires, now, moved)))]
pub fn moved_to_peer(
    asked: &[String],
    agent: &str,
    own: &str,
    stored: Option<&str>,
    expires: Option<i64>,
    now: Option<i64>,
) -> bool {
    let (Some(member), Some(expires), Some(now)) = (stored, expires, now) else {
        return false;
    };
    !member.is_empty() && member != own && expires > now && listed_at(asked, agent).is_some()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RefreshGuard {
    pub expiry: &'static str,
    pub refresh: &'static str,
    pub round: i64,
}

// Rule — An observation refresh uses the exact positive acquisition round, the expiry field and the next-refresh field.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures observation_refresh_guard_rule(round, guard)))]
pub fn refresh_guard(round: i64) -> Option<RefreshGuard> {
    if round <= 0 {
        return None;
    }
    Some(RefreshGuard {
        expiry: "$expires_at",
        refresh: "$next_refresh_at",
        round,
    })
}
