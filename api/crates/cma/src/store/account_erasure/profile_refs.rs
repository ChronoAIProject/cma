//! Retire retained immutable pins and physically remove unused authoring data.
use super::{
    profile_discovery_rules::{profile_capacity_subject, ProfilePageSize},
    profile_parent_rules::{
        profile_changed, profile_parent, profile_parent_guard, profile_revision_guard,
        profile_target, ProfileParentAction, ProfileTarget,
    },
    references::Redaction,
    Error,
};
use crate::store::durability::majority_collection;
use mongodb::{
    bson::{doc, Bson, Document},
    Database,
};
use std::collections::{BTreeMap, BTreeSet};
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
// formal: core — Record the retained Profile result and attribute serialized growth after the page. | MongoDB and BSON | Compare the same cohort before and after applying the page, including its transition to retained keys. | store::account_erasure::profile_discovery_rules::profile_capacity_subject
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
    let after = super::progress::contributions(cursor, contexts)?;
    cursor.capacity_subject = page_capacity_subject(&before, &after).map(str::to_owned);
    Ok(complete)
}

// formal: core — Report the checked growth attribution over every measured account. | BTreeMap | Use the original subject order and pair each current amount with its previous amount. | store::account_erasure::profile_discovery_rules::profile_capacity_subject
fn page_capacity_subject<'a>(
    before: &BTreeMap<String, usize>,
    after: &'a BTreeMap<String, usize>,
) -> Option<&'a str> {
    let sizes: Vec<_> = after
        .iter()
        .map(|(subject, &bytes)| ProfilePageSize {
            subject,
            before: before.get(subject).copied().unwrap_or(0),
            after: bytes,
        })
        .collect();
    profile_capacity_subject(&sizes)
}

#[cfg(test)]
#[test]
fn profile_page_attributes_the_largest_growth_and_keeps_the_last_equal_owner() {
    let before = BTreeMap::from([("a".into(), 3), ("c".into(), usize::MAX), ("gone".into(), 7)]);
    let after = BTreeMap::from([("a".into(), 8), ("b".into(), 5), ("c".into(), 9)]);
    assert_eq!(page_capacity_subject(&before, &after), Some("b"));

    let larger_first = BTreeMap::from([("a".into(), usize::MAX), ("b".into(), 1)]);
    assert_eq!(page_capacity_subject(&before, &larger_first), Some("a"));
    assert_eq!(page_capacity_subject(&before, &before), None);
    assert_eq!(page_capacity_subject(&before, &BTreeMap::new()), None);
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
            let changed = profiles.update_one(exact_parent(&parent)?, update).await?;
            return Ok(if profile_changed(changed.modified_count) {
                Redaction::Updated
            } else {
                Redaction::Conflict
            });
        }
        ProfileParentAction::DeleteAggregate => exact_parent(&parent)?,
        ProfileParentAction::DeleteRevision => exact_revision(row)?,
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

// formal: core — Bind every checked parent guard field to the same stored snapshot. | MongoDB server | Keep the identity index and compare each read field's actual BSON type and value or absence. | store::account_erasure::profile_parent_rules::profile_parent_guard
fn exact_parent(row: &Document) -> Result<Document, Error> {
    let id = row
        .get("_id")
        .ok_or(Error::InvalidRecord("Profile identity"))?;
    Ok(exact_profile_snapshot(row, id, &profile_parent_guard()))
}

// formal: core — Keep a revision delete bound to the stored identity, Profile and revision record. | MongoDB server | Compare each checked field's BSON type and value or absence before deleting. | store::account_erasure::profile_parent_rules::profile_revision_guard
fn exact_revision(row: &Document) -> Result<Document, Error> {
    let id = row
        .get("_id")
        .ok_or(Error::InvalidRecord("Profile revision identity"))?;
    if !row.contains_key("record") {
        return Err(Error::InvalidRecord("Profile revision content"));
    }
    Ok(exact_profile_snapshot(row, id, &profile_revision_guard()))
}

// formal: core — Render the checked snapshot fields with the shared exact BSON comparator. | MongoDB server | Apply the exact type and value comparison to every stored field passed by the guard. | store::account_erasure::profile_parent_rules::profile_parent_guard
fn exact_profile_snapshot(row: &Document, id: &Bson, fields: &[&str]) -> Document {
    let comparisons: Vec<_> = fields
        .iter()
        .map(|field| super::guards::as_read(field, row.get(*field)))
        .collect();
    doc! {"_id":id,"$expr":{"$and":comparisons}}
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

#[cfg(test)]
#[test]
fn profile_snapshot_guards_include_the_exact_fence_and_revision_content() {
    let parent = doc! {"_id":"sbp_parent","owner":"subject","account_erasure_fenced":true};
    let revision =
        doc! {"_id":"sbp_parent:0000000001","profile_id":"sbp_parent","record":{"name":"draft"}};
    assert_eq!(
        exact_parent(&parent).unwrap(),
        doc! {
            "_id":"sbp_parent","$expr":{"$and":profile_parent_guard().map(|field|
                super::guards::as_read(field, parent.get(field))
            ).to_vec()},
        }
    );
    assert_eq!(
        exact_revision(&revision).unwrap(),
        doc! {
            "_id":"sbp_parent:0000000001","$expr":{"$and":profile_revision_guard().map(|field|
                super::guards::as_read(field, revision.get(field))
            ).to_vec()},
        }
    );
    assert_eq!(profile_revision_guard(), ["_id", "profile_id", "record"]);
    assert!(exact_revision(&doc! {"_id":"sbp_parent:0000000001"}).is_err());
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn profile_write_snapshot_refuses_array_replacements_and_foreign_revisions() {
    let db = super::tests::database().await;
    let profiles = majority_collection::<Document>(&db, "sandbox_profiles");
    let revisions = majority_collection::<Document>(&db, "sandbox_profile_revisions");
    let original = doc! {
        "_id":"sbp_parent","owner":"subject","draft_version":4_i64,
        "account_erasure_fenced":true,
        "account_erasure_fenced_at":mongodb::bson::DateTime::from_millis(9),
    };
    profiles.insert_one(original.clone()).await.unwrap();
    let parent_guard = exact_parent(&original).unwrap();
    assert_eq!(
        profiles
            .count_documents(parent_guard.clone())
            .await
            .unwrap(),
        1
    );
    for fields in [
        doc! {"owner":["subject"],"account_erasure_fenced":true},
        doc! {"owner":"subject","account_erasure_fenced":[true]},
    ] {
        profiles
            .update_one(doc! {"_id":"sbp_parent"}, doc! {"$set":fields})
            .await
            .unwrap();
        assert_eq!(
            profiles
                .count_documents(doc! {"owner":"subject","account_erasure_fenced":true})
                .await
                .unwrap(),
            1
        );
        let replaced = profiles
            .update_one(
                parent_guard.clone(),
                doc! {"$set":{"name":"should not be written"}},
            )
            .await
            .unwrap();
        assert_eq!(replaced.matched_count, 0);
        assert_eq!(
            profiles
                .delete_one(parent_guard.clone())
                .await
                .unwrap()
                .deleted_count,
            0
        );
    }

    let content = doc! {"profile_id":"sbp_parent","revision":1_i64,"content":{}};
    let revision = doc! {"_id":"sbp_parent:0000000001","profile_id":"sbp_parent","record":&content};
    revisions.insert_one(revision.clone()).await.unwrap();
    let revision_guard = exact_revision(&revision).unwrap();
    assert_eq!(
        revisions
            .count_documents(revision_guard.clone())
            .await
            .unwrap(),
        1
    );
    revisions
        .update_one(
            doc! {"_id":"sbp_parent:0000000001"},
            doc! {"$set":{"record":[&content]}},
        )
        .await
        .unwrap();
    assert_eq!(
        revisions
            .count_documents(doc! {"record":&content})
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        revisions
            .delete_one(revision_guard.clone())
            .await
            .unwrap()
            .deleted_count,
        0
    );
    revisions
        .update_one(
            doc! {"_id":"sbp_parent:0000000001"},
            doc! {"$set":{"record":&content,"profile_id":"sbp_alternate"}},
        )
        .await
        .unwrap();
    assert_eq!(
        revisions
            .delete_one(revision_guard)
            .await
            .unwrap()
            .deleted_count,
        0
    );
    assert_eq!(profiles.count_documents(doc! {}).await.unwrap(), 1);
    assert_eq!(revisions.count_documents(doc! {}).await.unwrap(), 1);
    db.drop().await.unwrap();
}
