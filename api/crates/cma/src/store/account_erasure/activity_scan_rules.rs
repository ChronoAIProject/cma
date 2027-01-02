//! Decisions in the account erasure scan of organization activity.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("activity_scan_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ActivityColumn {
    Actor,
    RecordedAt,
    Identity,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivitySeek {
    pub equal: [Option<ActivityColumn>; 2],
    pub next: ActivityColumn,
    pub compare: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivityReadPlan {
    pub activity: &'static str,
    pub policies: &'static str,
    pub actor: &'static str,
    pub target: &'static str,
    pub target_kind: &'static str,
    pub resource: &'static str,
    pub recorded_at: &'static str,
    pub id: &'static str,
    pub owner_kind: &'static str,
    pub organization: &'static str,
    pub actor_sort: i32,
    pub tail_sort: i32,
    pub seek: [ActivitySeek; 3],
}

/// Read actor activity in ascending actor and descending time and identity order.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures erasure_activity_read_rule(plan)))]
pub fn activity_read_plan() -> ActivityReadPlan {
    ActivityReadPlan {
        activity: "activity",
        policies: "resource_policies",
        actor: "record.actor",
        target: "record.target",
        target_kind: "record.target.kind",
        resource: "resource",
        recorded_at: "recorded_at",
        id: "_id",
        owner_kind: "owner_kind",
        organization: "organization",
        actor_sort: 1,
        tail_sort: -1,
        seek: [
            ActivitySeek {
                equal: [None, None],
                next: ActivityColumn::Actor,
                compare: "$gt",
            },
            ActivitySeek {
                equal: [Some(ActivityColumn::Actor), None],
                next: ActivityColumn::RecordedAt,
                compare: "$lt",
            },
            ActivitySeek {
                equal: [
                    Some(ActivityColumn::Actor),
                    Some(ActivityColumn::RecordedAt),
                ],
                next: ActivityColumn::Identity,
                compare: "$lt",
            },
        ],
    }
}

/// Attribute a target to each exact matching subject in cohort order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures erasure_activity_actor_rule(actors@, subjects@, result@),
))]
pub fn activity_actor_indexes(actors: &[&str], subjects: &[&str]) -> Vec<usize> {
    let mut indexes = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= subjects.len(),
            indexes@ == activity_matching_subjects(actors@, subjects@, index as nat),
        decreases subjects.len() - index,
    ))]
    while index < subjects.len() {
        let subject = subjects[index];
        let mut actor = 0;
        let mut matched = false;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant actor <= actors.len(), index < subjects.len(), subject == subjects@[index as int],
                matched ==> activity_has_actor(actors@, subject),
                !matched ==> forall |i: int| 0 <= i < actor ==> #[trigger] actors@[i]@ != subject@,
            decreases actors.len() - actor,
        ))]
        while actor < actors.len() && !matched {
            matched = actors[actor] == subject;
            #[cfg(verus_keep_ghost)]
            proof! {
                if matched {
                    assert(activity_has_actor(actors@, subject)) by {
                        assert(actors@[actor as int]@ == subject@);
                    }
                }
            }
            actor += 1;
        }
        if matched {
            indexes.push(index);
        }
        index += 1;
    }
    indexes
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivityEvidence<'a> {
    pub target: Option<&'a str>,
    pub actors: Vec<&'a str>,
}

/// Attribute every row before grouping the results by target for the policy read.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures erasure_activity_page_rule(rows@, subjects@, result@),
))]
pub fn activity_page_attribution<'a>(
    rows: &[ActivityEvidence<'a>],
    subjects: &[&str],
) -> Vec<Option<(&'a str, Vec<usize>)>> {
    let mut result = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), result@.len() == index,
            forall |i: int| 0 <= i < index ==> activity_attributed_row(rows@[i], subjects@, #[trigger] result@[i]),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let attributed = match rows[index].target {
            Some(target) => {
                let indexes = activity_actor_indexes(rows[index].actors.as_slice(), subjects);
                Some((target, indexes))
            }
            None => None,
        };
        result.push(attributed);
        index += 1;
    }
    result
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ActivityPolicyOwner {
    Person,
    Organization,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ActivityPolicyEffect<'a> {
    Ignore,
    MissingIdentity,
    Protect(&'a str),
}

/// Grant protection only after a decoded organization policy names a scalar root.
#[cfg_attr(verus_keep_ghost, verus_spec(effect =>
    ensures erasure_activity_policy_rule(owner, id, effect),
))]
pub fn activity_policy_effect(
    id: Option<&str>,
    owner: ActivityPolicyOwner,
) -> ActivityPolicyEffect<'_> {
    match owner {
        ActivityPolicyOwner::Person => ActivityPolicyEffect::Ignore,
        ActivityPolicyOwner::Organization => match id {
            Some(id) => ActivityPolicyEffect::Protect(id),
            None => ActivityPolicyEffect::MissingIdentity,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivityTail<'a, T> {
    pub actor: Option<&'a str>,
    pub timestamp: Option<&'a T>,
    pub id: Option<&'a T>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ActivityPageEnd<'a, T> {
    End,
    MissingRow,
    MissingActor,
    InvalidPosition(&'a str),
    Continue(&'a str, &'a T, &'a T),
}

/// Continue from the actual final row of a full page, checking its fields in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures erasure_activity_cursor_rule(count, limit, tail, result),
))]
pub fn activity_page_end<T>(
    count: usize,
    limit: usize,
    tail: Option<ActivityTail<'_, T>>,
) -> ActivityPageEnd<'_, T> {
    if count < limit {
        return ActivityPageEnd::End;
    }
    let Some(tail) = tail else {
        return ActivityPageEnd::MissingRow;
    };
    let Some(actor) = tail.actor else {
        return ActivityPageEnd::MissingActor;
    };
    match (tail.timestamp, tail.id) {
        (Some(timestamp), Some(id)) => ActivityPageEnd::Continue(actor, timestamp, id),
        _ => ActivityPageEnd::InvalidPosition(actor),
    }
}
