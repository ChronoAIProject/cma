//! Actor attribution supplies organization candidates, never personal ownership.
use super::super::super::{
    activity_scan_rules::{
        activity_actor_indexes, activity_page_attribution, activity_page_end,
        activity_policy_effect, activity_read_plan, ActivityColumn, ActivityEvidence,
        ActivityPageEnd, ActivityPolicyEffect, ActivityPolicyOwner, ActivityReadPlan, ActivityTail,
    },
    selectors::strings,
};
use super::{Context, Error, Set, PAGE};
use crate::store::durability::majority_collection;
use futures_util::TryStreamExt;
use layer2_core::resource_access::ResourceOwner;
use mongodb::{
    bson::{doc, Bson, Document},
    Database,
};
use std::collections::BTreeMap;

// formal: core — Apply the checked activity read order, actor attribution, decoded policy effect and last-row continuation. | MongoDB and BSON | Preserve the first read or decoding error and forward the exact policy identity to each matched context. | store::account_erasure::activity_scan_rules::activity_policy_effect
pub(super) async fn protect_organizations(
    db: &Database,
    contexts: &mut [Context],
) -> Result<(), Error> {
    let subjects: Vec<_> = contexts
        .iter()
        .map(|context| context.subject.clone())
        .collect();
    let subject_refs: Vec<_> = subjects.iter().map(String::as_str).collect();
    let read = activity_read_plan();
    let activity = majority_collection::<Document>(db, read.activity);
    let policies = majority_collection::<Document>(db, read.policies);
    let mut after: Option<(String, Bson, Bson)> = None;
    loop {
        let filter = activity_page_query(&read, &subjects, after.as_ref());
        // Follow the existing actor/time/identity index in its exact order.
        // This discovery is separate from the shared unindexed erasure scan;
        // every candidate page serves the whole cohort.
        let rows: Vec<_> = activity
            .find(filter)
            .projection(doc! {(read.id):1,(read.recorded_at):1,(read.actor):1,(read.target):1})
            .sort(doc! {(read.actor):read.actor_sort,(read.recorded_at):read.tail_sort,(read.id):read.tail_sort})
            .limit(PAGE)
            .batch_size(PAGE as u32)
            .await?
            .try_collect()
            .await?;
        let evidence: Vec<_> = rows
            .iter()
            .map(|row| {
                let target = super::super::super::identity_activity::sandbox_target(row);
                let actors = target.map_or_else(Vec::new, |_| strings(row, read.actor));
                ActivityEvidence { target, actors }
            })
            .collect();
        let mut candidates: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (id, indexes) in activity_page_attribution(&evidence, &subject_refs)
            .into_iter()
            .flatten()
        {
            if !indexes.is_empty() {
                candidates.entry(id).or_default().extend(indexes);
            }
        }
        if !candidates.is_empty() {
            let ids: Vec<_> = candidates.keys().copied().collect();
            let mut cursor = policies
                .find(doc! {
                    (read.id):{"$in":ids},(read.owner_kind):read.organization
                })
                .batch_size(PAGE as u32)
                .await?;
            while let Some(row) = cursor.try_next().await? {
                let id = row.get_str(read.id).ok();
                let matched = id.and_then(|id| candidates.get(id));
                let subject = matched
                    .and_then(|indexes| indexes.first())
                    .map_or("", |index| subject_refs[*index]);
                let policy = crate::store::resource_access::records::read_policy(&row)
                    .map_err(|_| Error::InvalidRecord(read.policies).attribute(subject))?;
                let kind = match policy.owner {
                    ResourceOwner::Person { .. } => ActivityPolicyOwner::Person,
                    ResourceOwner::Organization { .. } => ActivityPolicyOwner::Organization,
                };
                match activity_policy_effect(id, kind) {
                    ActivityPolicyEffect::Ignore => {}
                    ActivityPolicyEffect::MissingIdentity => {
                        return Err(Error::InvalidRecord(read.policies));
                    }
                    ActivityPolicyEffect::Protect(id) => {
                        for index in matched.into_iter().flatten() {
                            contexts[*index].protect(Set::Sandboxes, id);
                            contexts[*index]
                                .organization_sandboxes
                                .insert(id.to_owned());
                            contexts[*index].bounds()?;
                        }
                    }
                }
            }
        }
        let last = rows.last();
        let tail = last.map(|row| ActivityTail {
            actor: super::super::value(row, read.actor).and_then(Bson::as_str),
            timestamp: row
                .get(read.recorded_at)
                .filter(|value| matches!(value, Bson::DateTime(_))),
            id: row.get(read.id),
        });
        match activity_page_end(rows.len(), PAGE as usize, tail) {
            ActivityPageEnd::End => break,
            ActivityPageEnd::MissingRow => return Err(Error::InvalidRecord(read.activity)),
            ActivityPageEnd::MissingActor => {
                let subject = last
                    .and_then(|row| {
                        activity_actor_indexes(&strings(row, read.actor), &subject_refs)
                            .first()
                            .map(|index| subject_refs[*index])
                    })
                    .unwrap_or("");
                return Err(Error::InvalidRecord(read.activity).attribute(subject));
            }
            ActivityPageEnd::InvalidPosition(actor) => {
                return Err(Error::InvalidRecord(read.activity).attribute(actor));
            }
            ActivityPageEnd::Continue(actor, timestamp, id) => {
                after = Some((actor.to_owned(), timestamp.clone(), id.clone()));
            }
        }
    }
    Ok(())
}

// formal: core — Encode the checked actor, timestamp and identity continuation fields. | BSON | Bind each position value to its own selector and keep earlier values equal in the later branches. | store::account_erasure::activity_scan_rules::activity_read_plan
fn activity_page_query(
    read: &ActivityReadPlan,
    subjects: &[String],
    after: Option<&(String, Bson, Bson)>,
) -> Document {
    let mut filter = doc! {
        (read.actor):{"$in":subjects}, (read.target_kind):read.resource,
    };
    if let Some((actor, recorded_at, id)) = after {
        let actor = Bson::String(actor.clone());
        let position = |column| match column {
            ActivityColumn::Actor => (read.actor, &actor),
            ActivityColumn::RecordedAt => (read.recorded_at, recorded_at),
            ActivityColumn::Identity => (read.id, id),
        };
        let options: Vec<_> = read
            .seek
            .iter()
            .map(|seek| {
                let mut clause = Document::new();
                for &column in seek.equal.iter().flatten() {
                    let (field, value) = position(column);
                    clause.insert(field, value.clone());
                }
                let (field, value) = position(seek.next);
                clause.insert(field, doc! {(seek.compare): value});
                clause
            })
            .collect();
        filter.insert("$or", options);
    }
    filter
}

#[cfg(test)]
#[test]
fn activity_query_matches_the_full_three_key_position() {
    let read = activity_read_plan();
    let subjects = ["member".to_owned(), "auditor".to_owned()];
    let at = Bson::DateTime(mongodb::bson::DateTime::from_millis(23));
    let id = Bson::Int32(17);
    assert_eq!(
        activity_page_query(&read, &subjects, None),
        doc! {"record.actor":{"$in":["member","auditor"]},"record.target.kind":"resource"},
    );
    assert_eq!(
        activity_page_query(
            &read,
            &subjects,
            Some(&("member".into(), at.clone(), id.clone()))
        ),
        doc! {
            "record.actor":{"$in":["member","auditor"]},
            "record.target.kind":"resource",
            "$or":[
                {"record.actor":{"$gt":"member"}},
                {"record.actor":"member","recorded_at":{"$lt":&at}},
                {"record.actor":"member","recorded_at":&at,"_id":{"$lt":&id}},
            ],
        },
    );
}

#[cfg(test)]
#[test]
fn activity_attribution_keeps_every_matching_context() {
    let actors = ["other", "member", "auditor", "member"];
    let subjects = ["member", "bystander", "auditor", "member"];
    assert_eq!(activity_actor_indexes(&actors, &subjects), [0, 2, 3]);
    assert!(activity_actor_indexes(&[], &subjects).is_empty());
    assert!(activity_actor_indexes(&actors, &[]).is_empty());
}

#[cfg(test)]
#[test]
fn activity_page_keeps_attribution_from_both_ends_including_repeated_targets() {
    let rows = [
        ActivityEvidence {
            target: Some("same"),
            actors: vec!["member"],
        },
        ActivityEvidence {
            target: None,
            actors: vec!["member"],
        },
        ActivityEvidence {
            target: Some("same"),
            actors: vec!["auditor"],
        },
    ];
    assert_eq!(
        activity_page_attribution(&rows, &["member", "auditor"]),
        [Some(("same", vec![0])), None, Some(("same", vec![1]))]
    );
}

#[cfg(test)]
#[test]
fn activity_policy_requires_the_decoded_organization_and_scalar_identity() {
    assert!(matches!(
        activity_policy_effect(Some("person-root"), ActivityPolicyOwner::Person),
        ActivityPolicyEffect::Ignore
    ));
    assert!(matches!(
        activity_policy_effect(None, ActivityPolicyOwner::Organization),
        ActivityPolicyEffect::MissingIdentity
    ));
    assert!(matches!(
        activity_policy_effect(Some("org-root"), ActivityPolicyOwner::Organization),
        ActivityPolicyEffect::Protect("org-root")
    ));
}

#[cfg(test)]
#[test]
fn activity_cursor_keeps_the_original_actor_timestamp_and_identity() {
    let timestamp = Bson::DateTime(mongodb::bson::DateTime::from_millis(23));
    let id = Bson::Int32(17);
    assert!(matches!(
        activity_page_end::<Bson>(499, 500, None),
        ActivityPageEnd::End
    ));
    assert!(matches!(
        activity_page_end::<Bson>(500, 500, None),
        ActivityPageEnd::MissingRow
    ));
    assert!(matches!(
        activity_page_end(
            500,
            500,
            Some(ActivityTail {
                actor: None,
                timestamp: Some(&timestamp),
                id: Some(&id)
            })
        ),
        ActivityPageEnd::MissingActor
    ));
    assert!(matches!(
        activity_page_end(
            500,
            500,
            Some(ActivityTail {
                actor: Some("member"),
                timestamp: None,
                id: Some(&id)
            })
        ),
        ActivityPageEnd::InvalidPosition("member")
    ));
    assert!(matches!(
        activity_page_end(
            500,
            500,
            Some(ActivityTail {
                actor: Some("member"),
                timestamp: Some(&timestamp),
                id: None
            })
        ),
        ActivityPageEnd::InvalidPosition("member")
    ));
    assert!(matches!(
        activity_page_end(500, 500, Some(ActivityTail { actor: Some("member"), timestamp: Some(&timestamp), id: Some(&id) })),
        ActivityPageEnd::Continue("member", at, key) if at == &timestamp && key == &id
    ));
}
