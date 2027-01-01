//! Admit only the original observer's exact refresh row.

use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_refresh_rules_spec.rs");

pub type ObservationToken<'a> = (&'a str, &'a str, &'a str, u64);

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ObservationRefresh {
    Revoke,
    Renew,
    InspectSnapshot,
}

// Rule — A matching token and a positive window admit renewal. Only a successful renewal admits the snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observation_refresh_rule(original, returned, window, renewed, &result)))]
pub fn observation_refresh(
    original: ObservationToken<'_>,
    returned: ObservationToken<'_>,
    window: Ordering,
    renewed: Option<bool>,
) -> ObservationRefresh {
    if original.0 != returned.0
        || original.1 != returned.1
        || original.2 != returned.2
        || original.3 != returned.3
        || !matches!(window, Ordering::Less)
    {
        return ObservationRefresh::Revoke;
    }
    match renewed {
        None => ObservationRefresh::Renew,
        Some(true) => ObservationRefresh::InspectSnapshot,
        Some(false) => ObservationRefresh::Revoke,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationLaneAdmission {
    Refused,
    InspectCurrent,
    Current,
}

// Rule — Only the exact retained lane may be inspected, and only its current lease admits a subscriber.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observation_retained_lane_rule(original, selected, current, result)
))]
pub fn observation_retained_lane(
    original: ObservationToken<'_>,
    selected: ObservationToken<'_>,
    current: Option<bool>,
) -> ObservationLaneAdmission {
    if original.0 != selected.0
        || original.1 != selected.1
        || original.2 != selected.2
        || original.3 != selected.3
    {
        return ObservationLaneAdmission::Refused;
    }
    match current {
        None => ObservationLaneAdmission::InspectCurrent,
        Some(true) => ObservationLaneAdmission::Current,
        Some(false) => ObservationLaneAdmission::Refused,
    }
}

// Rule — Refresh a lane with a live subscriber, and consult its hint only on a hinted refresh.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    requires
        vstd::std_specs::iter::IteratorSpec::obeys_prophetic_iter_laws(&input),
        refresh_subscriber_answers(refresh_input_remaining(&input), active),
        hint_only && has_live_subscriber(refresh_input_remaining(&input), active)
            ==> refresh_hint_answer(hinted),
    ensures observation_refresh_lane_rule(refresh_input_remaining(&input), active, hint_only, hinted, selected),
))]
pub fn observation_refresh_lane<'a, Subscriber: 'a>(
    input: impl ExactSizeIterator<Item = &'a Subscriber>,
    active: impl Fn(&'a Subscriber) -> bool,
    hint_only: bool,
    hinted: impl FnOnce() -> bool,
) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost original = refresh_input_remaining(&input);
    }
    let mut subscribers = input;
    let mut remaining = subscribers.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            vstd::std_specs::iter::IteratorSpec::obeys_prophetic_iter_laws(&subscribers),
            original == refresh_input_remaining(&input),
            remaining == refresh_input_remaining(&subscribers).len(),
            original.len() >= refresh_input_remaining(&subscribers).len(),
            refresh_input_remaining(&subscribers) == original.skip(original.len() - refresh_input_remaining(&subscribers).len()),
            refresh_subscriber_answers(original, active),
            hint_only && has_live_subscriber(original, active) ==> refresh_hint_answer(hinted),
            forall |i: int| 0 <= i < original.len() - refresh_input_remaining(&subscribers).len() ==>
                #[trigger] active.ensures((original[i],), false),
        decreases remaining,
    ))]
    while remaining > 0 {
        let Some(subscriber) = subscribers.next() else {
            return false;
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(subscriber == original[original.len() - refresh_input_remaining(&subscribers).len() - 1]);
        }
        if active(subscriber) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let position = original.len() - refresh_input_remaining(&subscribers).len() - 1;
                assert(active.ensures((original[position],), true));
                assert(has_live_subscriber(original, active));
            }
            return !hint_only || hinted();
        }
        remaining -= 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if has_live_subscriber(original, active) {
            let position = choose |i: int| 0 <= i < original.len()
                && #[trigger] active.ensures((original[i],), true);
            assert(active.ensures((original[position],), false));
        }
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationRefreshSnapshot<'a, Snapshot, Error> {
    Skip,
    InspectError(&'a Error),
    Revoke,
    Deliver(&'a Result<Snapshot, Error>),
}

// Rule — A returned snapshot is delivered exactly. An unavailable Store error revokes rather than publishes.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures observation_refresh_snapshot_rule(observed, unavailable, &action),
))]
pub fn observation_refresh_snapshot<Snapshot, Error>(
    observed: &Option<Result<Snapshot, Error>>,
    unavailable: Option<bool>,
) -> ObservationRefreshSnapshot<'_, Snapshot, Error> {
    let Some(snapshot) = observed else {
        return ObservationRefreshSnapshot::Skip;
    };
    match snapshot {
        Ok(_) => ObservationRefreshSnapshot::Deliver(snapshot),
        Err(error) => match unavailable {
            None => ObservationRefreshSnapshot::InspectError(error),
            Some(true) => ObservationRefreshSnapshot::Revoke,
            Some(false) => ObservationRefreshSnapshot::Deliver(snapshot),
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationRefreshPublication<'a, Header, Error> {
    Keep,
    End,
    Publish(bool, &'a Result<Header, Error>),
}

// Rule — A terminal subscriber keeps its notice. A live subscriber receives the original result and ends only on error.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures observation_refresh_publication_rule(terminal, notice, &action),
))]
pub fn observation_refresh_publication<Header, Error>(
    terminal: bool,
    notice: Option<&Result<Header, Error>>,
) -> ObservationRefreshPublication<'_, Header, Error> {
    if terminal {
        return ObservationRefreshPublication::Keep;
    }
    match notice {
        Some(result) => ObservationRefreshPublication::Publish(result.is_err(), result),
        None => ObservationRefreshPublication::End,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationRefreshWake {
    Timer,
    Hint,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservationRefreshCycle {
    pub hinted_only: bool,
    pub reset_interval: bool,
}

// Rule — A timer runs a full refresh before restarting its interval; a hint runs only the pending hints.
#[cfg_attr(verus_keep_ghost, verus_spec(cycle =>
    ensures observation_refresh_cycle_rule(wake, &cycle),
))]
pub fn observation_refresh_cycle(wake: ObservationRefreshWake) -> ObservationRefreshCycle {
    match wake {
        ObservationRefreshWake::Timer => ObservationRefreshCycle {
            hinted_only: false,
            reset_interval: true,
        },
        ObservationRefreshWake::Hint => ObservationRefreshCycle {
            hinted_only: true,
            reset_interval: false,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationRefreshMembership<Error> {
    Skip,
    Refuse(Error),
    Inspect,
}

// Rule — Deliver only to an original cohort member and preserve its exact membership refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures observation_refresh_membership_rule(&observed, &action),
))]
pub fn observation_refresh_membership<Error>(
    observed: Option<Result<(), Error>>,
) -> ObservationRefreshMembership<Error> {
    match observed {
        None => ObservationRefreshMembership::Skip,
        Some(Err(error)) => ObservationRefreshMembership::Refuse(error),
        Some(Ok(())) => ObservationRefreshMembership::Inspect,
    }
}

// Rule — The refresh cohort receives the exact subscriber ID and authorization of each live member.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures observation_refresh_member_rule(terminal, id, authorization, selected),
))]
pub fn observation_refresh_member<Authorization>(
    terminal: bool,
    id: u64,
    authorization: &Authorization,
) -> Option<(u64, &Authorization)> {
    if terminal {
        None
    } else {
        Some((id, authorization))
    }
}

// Rule — Keep every selected refresh lane in traversal order, using each lane's exact observed answer.
#[cfg_attr(verus_keep_ghost, verus_spec(out =>
    requires
        vstd::std_specs::iter::IteratorSpec::obeys_prophetic_iter_laws(&input),
        observation_refresh_collect_answers(refresh_input_remaining(&input), select),
    ensures observation_refresh_collect_rule(refresh_input_remaining(&input), select, out@),
))]
pub fn observation_refresh_collect<'a, Lane: 'a, Authority>(
    input: impl ExactSizeIterator<Item = &'a Lane>,
    select: impl Fn(&'a Lane) -> Option<Authority>,
) -> Vec<Authority> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost original = refresh_input_remaining(&input);
    }
    let mut lanes = input;
    let mut remaining = lanes.len();
    let mut selected = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            vstd::std_specs::iter::IteratorSpec::obeys_prophetic_iter_laws(&lanes),
            original == refresh_input_remaining(&input),
            remaining == refresh_input_remaining(&lanes).len(),
            original.len() >= remaining,
            refresh_input_remaining(&lanes) == original.skip(original.len() - remaining),
            observation_refresh_collect_answers(original, select),
            selected@ == observation_refresh_prefix(original, select, (original.len() - remaining) as nat),
        decreases remaining,
    ))]
    while remaining > 0 {
        let Some(lane) = lanes.next() else {
            return selected;
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost position = (original.len() - remaining) as nat;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(lane == original[position as int]);
        }
        let answer = select(lane);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(select.ensures((lane,), answer));
            assert(select.ensures((lane,), observation_selected_lane(lane, select)));
            assert(answer == observation_selected_lane(lane, select));
        }
        if let Some(authority) = answer {
            selected.push(authority);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(observation_refresh_prefix(original, select, position + 1)
                == match answer {
                    Some(authority) => observation_refresh_prefix(original, select, position).push(authority),
                    None => observation_refresh_prefix(original, select, position),
                });
        }
        remaining -= 1;
    }
    selected
}
