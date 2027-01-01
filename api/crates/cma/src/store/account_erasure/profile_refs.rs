//! Retire retained immutable pins and physically remove unused authoring data.
use super::{
    profile_parent_rules::{
        profile_changed, profile_parent, profile_parent_guard, profile_target, ProfileParentAction,
        ProfileTarget,
    },
    references::Redaction,
    Error,
};
use crate::store::durability::majority_collection;
use mongodb::{
    bson::{doc, Bson, Document},
    Database,
};
use std::collections::BTreeSet;
mod discovery;
pub(super) use discovery::State as Discovery;
const REVISIONS: [&str; 3] = [
    "sandbox_profile_revisions",
    "workspace_profile_revisions",
    "agent_profile_revisions",
];

#[cfg(test)]
pub(super) async fn retained(
    db: &Database,
    subjects: &BTreeSet<String>,
) -> Result<BTreeSet<String>, Error> {
    super::indexes::ensure(db).await?;
    let mut state = Discovery::default();
    loop {
        if let Some(retained) = discovery::page(db, subjects, &BTreeSet::new(), &mut state).await? {
            return Ok(retained.pins);
        }
    }
}
pub(super) async fn page(
    db: &Database,
    contexts: &[super::context::Context],
    cursor: &mut super::Cursor,
) -> Result<bool, Error> {
    let before = super::progress::contributions(cursor, contexts)?;
    let organizations = contexts
        .iter()
        .flat_map(|context| context.organization_sandboxes.iter().cloned())
        .collect();
    let state = cursor
        .profile_discovery
        .get_or_insert_with(Discovery::default);
    let retained = discovery::page(db, &cursor.subjects, &organizations, state).await?;
    let complete = if let Some(retained) = retained {
        cursor.retained_profiles = Some(retained.pins);
        cursor.retained_profile_owners = retained.owners;
        cursor.profile_discovery = None;
        true
    } else {
        false
    };
    // Shared pages can contain several authors. Charge the actual largest
    // serialized growth, including graph-to-retained transitions, rather than
    // whichever small author happened to appear at the end of the page.
    cursor.capacity_subject = super::progress::contributions(cursor, contexts)?
        .into_iter()
        .filter_map(|(subject, bytes)| {
            let growth = bytes.saturating_sub(before.get(&subject).copied().unwrap_or(0));
            (growth > 0).then_some((subject, growth))
        })
        .max_by_key(|(_, growth)| *growth)
        .map(|(subject, _)| subject);
    Ok(complete)
}
// formal: core — Apply the checked Profile parent verdict and report the original MongoDB count. | MongoDB and retained Profile state | Keep the actual parent identity, scalar fence, retained pin and draft version together. | store::account_erasure::profile_parent_rules::profile_parent
pub(super) async fn apply(
    db: &Database,
    collection: &str,
    row: &Document,
    subjects: &BTreeSet<String>,
    retained: &mut BTreeSet<String>,
    now: &str,
) -> Result<Redaction, Error> {
    let target = profile_target(collection);
    let (aggregate, identity_field) = match target {
        ProfileTarget::Revision {
            aggregate,
            identity_field,
        } => (aggregate, identity_field),
        ProfileTarget::Aggregate {
            collection,
            identity_field,
        } => (collection, identity_field),
    };
    let id = row
        .get_str(identity_field)
        .map_err(|_| Error::InvalidRecord("Profile identity"))?;
    let profiles = majority_collection::<Document>(db, aggregate);
    let Some(parent) = profiles.find_one(doc! {"_id":id}).await? else {
        return Ok(Redaction::Unchanged);
    };
    let action = profile_parent_action(target, &parent, id, row, subjects, retained);

    let filter = match action {
        ProfileParentAction::Preserve => return Ok(Redaction::Unchanged),
        ProfileParentAction::RequireDrain => return Ok(Redaction::DrainRequired),
        ProfileParentAction::InvalidVersion => {
            return Err(Error::InvalidRecord("Profile draft version"));
        }
        ProfileParentAction::Retire {
            draft,
            disable_warmup,
        } => {
            let mut update = doc! {"$set":{
                "owner":layer2_core::DELETED_ACCOUNT_SUBJECT,"record.owner":layer2_core::DELETED_ACCOUNT_SUBJECT,
                "visibility":"private","record.visibility":"private","retired_at":now,"record.retired_at":now,
                "name":"","record.name":"","description":"","record.description":"",
                "draft_version":draft,"record.draft_version":draft,"account_erasure_retained":true,
            },"$unset":{"record.draft":"","record.forked_from":""}};
            if disable_warmup {
                update
                    .get_document_mut("$set")
                    .unwrap()
                    .insert("record.availability.warmup_enabled", false);
            }
            let changed = profiles.update_one(exact_parent(&parent), update).await?;
            return Ok(if profile_changed(changed.modified_count) {
                Redaction::Updated
            } else {
                Redaction::Conflict
            });
        }
        ProfileParentAction::DeleteAggregate => exact_parent(&parent),
        ProfileParentAction::DeleteRevision => doc! {
            "_id":row.get("_id").cloned().ok_or(Error::InvalidRecord("Profile revision identity"))?,
            "record":row.get("record").cloned().ok_or(Error::InvalidRecord("Profile revision content"))?,
        },
    };
    let records = majority_collection::<Document>(db, collection);
    Ok(
        if profile_changed(records.delete_one(filter).await?.deleted_count) {
            Redaction::Deleted
        } else {
            Redaction::Conflict
        },
    )
}

// formal: core — Read the actual scalar owner, fence and retained identities for the parent rule. | BSON and BTreeSet | Use the observed parent and original revision key without supplying authority for absent or malformed fields. | store::account_erasure::profile_parent_rules::profile_parent
fn profile_parent_action(
    target: ProfileTarget<'_>,
    parent: &Document,
    id: &str,
    row: &Document,
    subjects: &BTreeSet<String>,
    retained: &BTreeSet<String>,
) -> ProfileParentAction {
    profile_parent(
        target,
        discovery::profile_member(subjects, parent.get_str("owner").ok()),
        parent.get_bool("account_erasure_fenced").ok(),
        parent.get_datetime("account_erasure_fenced_at").is_ok(),
        discovery::profile_member(retained, Some(id)),
        discovery::profile_member(retained, row.get_str("_id").ok()),
        parent.get_i64("draft_version").ok(),
    )
}

// formal: core — Assemble the snapshot guard fields named by the checked parent plan. | BSON | Read the same parent snapshot for every field. | store::account_erasure::profile_parent_rules::profile_parent_guard
fn exact_parent(row: &Document) -> Document {
    let mut filter = doc! {};
    for field in profile_parent_guard() {
        filter.insert(field, row.get(field).cloned().unwrap_or(Bson::Null));
    }
    filter
}

#[cfg(test)]
#[test]
fn profile_parent_routes_actual_owner_fence_and_retained_identity() {
    let id = "sbp_parent";
    let revision_id = "sbp_parent:0000000001";
    let row = doc! {"_id":revision_id,"profile_id":id};
    let parent = doc! {
        "_id":id,
        "owner":"subject",
        "draft_version":4_i64,
        "account_erasure_fenced":true,
        "account_erasure_fenced_at":mongodb::bson::DateTime::from_millis(1),
    };
    let subjects = ["subject".into()].into();
    let retained = [id.to_owned(), revision_id.to_owned()].into();
    let revision = profile_target("sandbox_profile_revisions");
    let aggregate = profile_target("sandbox_profiles");
    assert!(matches!(
        revision,
        ProfileTarget::Revision {
            aggregate: "sandbox_profiles",
            identity_field: "profile_id"
        }
    ));
    assert_eq!(
        profile_parent_action(revision, &parent, id, &row, &subjects, &retained),
        ProfileParentAction::Preserve,
    );
    assert_eq!(
        profile_parent_action(aggregate, &parent, id, &row, &subjects, &retained),
        ProfileParentAction::Retire {
            draft: 5,
            disable_warmup: true
        },
    );
    assert_eq!(
        profile_parent_action(aggregate, &parent, id, &row, &subjects, &BTreeSet::new()),
        ProfileParentAction::DeleteAggregate,
    );
    let mut unfenced = parent.clone();
    unfenced.remove("account_erasure_fenced_at");
    assert_eq!(
        profile_parent_action(aggregate, &unfenced, id, &row, &subjects, &BTreeSet::new()),
        ProfileParentAction::RequireDrain,
    );
    let mut wrong_owner = parent;
    wrong_owner.insert("owner", ["subject"]);
    assert_eq!(
        profile_parent_action(aggregate, &wrong_owner, id, &row, &subjects, &retained),
        ProfileParentAction::Preserve,
    );
    assert_eq!(
        profile_parent_guard(),
        [
            "_id",
            "owner",
            "draft_version",
            "last_revision",
            "trigger_publication_fence",
            "account_erasure_fenced",
            "account_erasure_fenced_at"
        ],
    );
    assert!(!profile_changed(0) && profile_changed(1) && !profile_changed(2));
}
