verus! {

pub open spec fn erasure_activity_read_rule(plan: ActivityReadPlan) -> bool {
    &&& plan.activity@ == "activity"@
    &&& plan.policies@ == "resource_policies"@
    &&& plan.actor@ == "record.actor"@
    &&& plan.target@ == "record.target"@
    &&& plan.target_kind@ == "record.target.kind"@
    &&& plan.resource@ == "resource"@
    &&& plan.recorded_at@ == "recorded_at"@
    &&& plan.id@ == "_id"@
    &&& plan.owner_kind@ == "owner_kind"@
    &&& plan.organization@ == "organization"@
    &&& plan.actor_sort == 1
    &&& plan.tail_sort == -1
    &&& plan.seek@[0].equal@ =~= seq![None, None]
    &&& plan.seek@[0].next is Actor
    &&& plan.seek@[0].compare@ == "$gt"@
    &&& plan.seek@[1].equal@ =~= seq![Some(ActivityColumn::Actor), None]
    &&& plan.seek@[1].next is RecordedAt
    &&& plan.seek@[1].compare@ == "$lt"@
    &&& plan.seek@[2].equal@ =~= seq![Some(ActivityColumn::Actor), Some(ActivityColumn::RecordedAt)]
    &&& plan.seek@[2].next is Identity
    &&& plan.seek@[2].compare@ == "$lt"@
}

pub open spec fn activity_has_actor(actors: Seq<&str>, subject: &str) -> bool {
    exists |i: int| 0 <= i < actors.len() && #[trigger] actors[i]@ == subject@
}

pub open spec fn activity_matching_subjects(
    actors: Seq<&str>, subjects: Seq<&str>, count: nat,
) -> Seq<usize>
    decreases count,
{
    if count == 0 {
        Seq::empty()
    } else {
        let earlier = activity_matching_subjects(actors, subjects, (count - 1) as nat);
        if activity_has_actor(actors, subjects[count - 1]) {
            earlier.push((count - 1) as usize)
        } else {
            earlier
        }
    }
}

pub open spec fn erasure_activity_actor_rule(
    actors: Seq<&str>, subjects: Seq<&str>, indexes: Seq<usize>,
) -> bool {
    indexes == activity_matching_subjects(actors, subjects, subjects.len())
}

pub open spec fn activity_attributed_row(
    row: ActivityEvidence<'_>, subjects: Seq<&str>, result: Option<(&str, Vec<usize>)>,
) -> bool {
    match row.target {
        None => result is None,
        Some(expected) => result matches Some((id, indexes))
            && id@ == expected@
            && erasure_activity_actor_rule(row.actors@, subjects, indexes@),
    }
}

pub open spec fn erasure_activity_page_rule(
    rows: Seq<ActivityEvidence<'_>>, subjects: Seq<&str>, result: Seq<Option<(&str, Vec<usize>)>>,
) -> bool {
    result.len() == rows.len()
    && forall |i: int| 0 <= i < rows.len() ==> activity_attributed_row(rows[i], subjects, #[trigger] result[i])
}

pub open spec fn erasure_activity_policy_rule(
    owner: ActivityPolicyOwner, id: Option<&str>, effect: ActivityPolicyEffect<'_>,
) -> bool {
    match owner {
        ActivityPolicyOwner::Person => effect is Ignore,
        ActivityPolicyOwner::Organization => match id {
            None => effect is MissingIdentity,
            Some(id) => effect matches ActivityPolicyEffect::Protect(root) && root@ == id@,
        },
    }
}

pub open spec fn erasure_activity_cursor_rule<T>(
    count: usize, limit: usize, tail: Option<ActivityTail<'_, T>>, result: ActivityPageEnd<'_, T>,
) -> bool {
    if count < limit {
        result is End
    } else {
        match tail {
            None => result is MissingRow,
            Some(tail) => match tail.actor {
                None => result is MissingActor,
                Some(actor) => match (tail.timestamp, tail.id) {
                    (Some(timestamp), Some(id)) =>
                        result matches ActivityPageEnd::Continue(a, t, i)
                            && a@ == actor@ && t == timestamp && i == id,
                    _ => result matches ActivityPageEnd::InvalidPosition(a) && a@ == actor@,
                },
            },
        }
    }
}

}
