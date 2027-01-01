//! Which commands cost money, and when a held reservation is given back.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("credit_rules_spec.rs");

use super::admission_rules::{Decision, Owner, StoreEnd, Work};

// Rule — A message, a steering and an answered approval can start paid work. A Stop and an aborted approval cannot.
#[cfg_attr(verus_keep_ghost, verus_spec(billable => ensures billable_command_rule(work, billable)))]
pub fn billable_command(work: Work) -> bool {
    match work {
        Work::Message | Work::Steer => true,
        Work::Answer(Decision::Allow | Decision::Deny) => true,
        Work::Answer(Decision::Abort) | Work::Interrupt => false,
    }
}

/// The command and the response that a reservation pays for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Paid<'a> {
    pub command: &'a str,
    pub response: &'a str,
}

/// The command and the response of a stored receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct Saved<'a> {
    pub command: &'a str,
    pub response: Option<&'a str>,
}

// Rule — A hold is given back when the store has refused the command or returns a receipt that the hold does not pay for. After a created or an uncertain command it stays.
#[cfg_attr(verus_keep_ghost, verus_spec(refused => ensures hold_refused_rule(end, held, saved, refused)))]
pub fn hold_refused(end: StoreEnd, held: Option<Paid<'_>>, saved: Option<Saved<'_>>) -> bool {
    match end {
        StoreEnd::Existing => match (held, saved) {
            (Some(held), Some(saved)) => {
                let same_response = match saved.response {
                    Some(response) => response == held.response,
                    None => false,
                };
                !(held.command == saved.command && same_response)
            }
            _ => true,
        },
        StoreEnd::Created | StoreEnd::Undecided | StoreEnd::Unavailable => false,
        StoreEnd::KnownAborted | StoreEnd::Conflict | StoreEnd::Refused => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Route {
    /// Under the grant of an owner's Guild launch.
    Launch,
    /// At the Sandbox fence that the caller has observed.
    Fenced(u64),
    /// Behind the running turn that was observed.
    Append,
    Ordinary,
}

// Rule — A grant decides the way of a reservation before a Sandbox fence, and a fence before an observed running turn.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures reservation_route_rule(launch, fence, append, route)))]
pub fn reservation_route(launch: bool, fence: Option<u64>, append: bool) -> Route {
    match fence {
        _ if launch => Route::Launch,
        Some(fence) => Route::Fenced(fence),
        None if append => Route::Append,
        None => Route::Ordinary,
    }
}

// Rule — A prepared answer of the outer operation stays valid only for a created command.
#[cfg_attr(verus_keep_ghost, verus_spec(stays => ensures keeps_outer_answer_rule(end, stays)))]
pub fn keeps_outer_answer(end: Option<StoreEnd>) -> bool {
    match end {
        Some(StoreEnd::Created) => true,
        _ => false,
    }
}

// Rule — The permission is checked again after the commit, except for an unpaid command of its personal owner that was created together with its outer answer.
#[cfg_attr(verus_keep_ghost, verus_spec(again => ensures final_fence_rule(needs_money, end, sealed, personal, again)))]
pub fn final_fence(needs_money: bool, end: Option<StoreEnd>, sealed: bool, personal: bool) -> bool {
    needs_money || !keeps_outer_answer(end) || !sealed || !personal
}

// Rule — A command is personal when its permission does not end, no binding carries it and the Sandbox belongs to the caller as a person.
#[cfg_attr(verus_keep_ghost, verus_spec(personal => ensures personal_command_rule(bound, permission_ends, permitted, owner, caller, personal)))]
pub fn personal_command(
    bound: bool,
    permission_ends: bool,
    permitted: bool,
    owner: Option<Owner<'_>>,
    caller: &str,
) -> bool {
    match owner {
        Some(owner) => {
            !bound && !permission_ends && permitted && owner.person && owner.subject == caller
        }
        None => false,
    }
}
