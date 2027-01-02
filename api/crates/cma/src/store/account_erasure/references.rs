//! Revision-fenced redaction of references held by other accounts.
use super::reference_content_rules::{
    budget_enabled_after_redaction, content_route, document_mentions_subject, keep_reference,
    observed_content_route, settings_entry_removed, share_mentions_subject, ContentRoute,
};
use super::reference_rules::{share_revocation_timestamp, ShareRevocation};
use super::residue_rules::observed_any;
use super::Error;
use crate::store::{durability::majority_collection, resource_access::records};
use layer2_core::{
    document_artifacts::{DocumentError, DocumentStore},
    resource_access::{AgentShareAudience, ResourceShare},
    SandboxId,
};
use mongodb::{
    bson::{self, doc, Bson, Document},
    Database,
};
use std::collections::BTreeSet;
#[path = "reference_gates.rs"]
mod gates;
#[path = "share_policy.rs"]
mod share_policy;

pub(super) use super::batch_rules::Redaction;

#[cfg(test)]
pub(super) async fn redact(
    db: &Database,
    collection: &str,
    row: &Document,
    subjects: &BTreeSet<String>,
) -> Result<Redaction, Error> {
    redact_with_agents(
        db,
        collection,
        row,
        subjects,
        &BTreeSet::new(),
        &layer2_core::now_rfc3339(),
    )
    .await
}

pub(super) async fn redact_with_agents(
    db: &Database,
    collection: &str,
    row: &Document,
    subjects: &BTreeSet<String>,
    agents: &BTreeSet<String>,
    now: &str,
) -> Result<Redaction, Error> {
    let identity = super::identity_refs::redact(db, collection, row, subjects).await?;
    if matches!(identity, Redaction::Conflict | Redaction::Waiting) {
        return Ok(identity);
    }
    let fresh = if identity == Redaction::Updated {
        majority_collection::<Document>(db, collection).find_one(doc! {"_id":row.get("_id").cloned().ok_or(Error::InvalidRecord(collection_name(collection)))?}).await?
    } else {
        None
    };
    if identity == Redaction::Updated && fresh.is_none() {
        return Ok(identity);
    }
    let outcome = redact_content(
        db,
        collection,
        fresh.as_ref().unwrap_or(row),
        subjects,
        agents,
        now,
    )
    .await?;
    Ok(if outcome == Redaction::Unchanged {
        identity
    } else {
        outcome
    })
}
fn collection_name(collection: &str) -> &'static str {
    super::catalog::ERASURE
        .iter()
        .find(|entry| entry.collection == collection)
        .map_or("reference collection", |entry| entry.collection)
}
// formal: core — Use only the eligible retained-reference handler. | MongoDB and retained content codecs | Execute exactly the observed route. | store::account_erasure::reference_content_rules::observed_content_route
pub(super) async fn redact_content(
    db: &Database,
    collection: &str,
    row: &Document,
    subjects: &BTreeSet<String>,
    agents: &BTreeSet<String>,
    now: &str,
) -> Result<Redaction, Error> {
    match route_for_row(collection, row, subjects) {
        ContentRoute::Gate => gates::redact(db, row, subjects, agents, now).await,
        ContentRoute::Document => document(db, row, subjects).await,
        ContentRoute::Share => share(db, row, subjects, now).await,
        ContentRoute::ShareReceipt => receipt(db, row, subjects).await,
        ContentRoute::TriggerRevision => trigger_revision(db, row).await,
        ContentRoute::Settings => settings(db, row, subjects).await,
        ContentRoute::Unchanged => Ok(Redaction::Unchanged),
    }
}

// formal: core — Read only the subject evidence for the exact retained collection. | BSON schema fields | Use the checked join of the selected route and its evidence. | store::account_erasure::reference_content_rules::observed_content_route
fn route_for_row(collection: &str, row: &Document, subjects: &BTreeSet<String>) -> ContentRoute {
    let route = content_route(collection);
    let matched = match route {
        ContentRoute::Gate | ContentRoute::Unchanged => false,
        ContentRoute::Document => document_mentions(row, subjects),
        ContentRoute::Share => observed_any(&[
            share_mentions(row.get_document("record").ok(), subjects),
            array_mentions(row.get_array("accepted_subjects").ok(), subjects),
        ]),
        ContentRoute::ShareReceipt => share_mentions(
            row.get_document("record")
                .ok()
                .and_then(|record| record.get_document("share").ok()),
            subjects,
        ),
        ContentRoute::TriggerRevision => field_mentions(Some(row), "owner", subjects),
        ContentRoute::Settings => settings_mentions(row, subjects),
    };
    observed_content_route(route, matched)
}

// formal: core — Match exact scalar identities in the actual retained array. | BSON array | Feed each original string membership to the checked complete fold. | store::account_erasure::residue_rules::observed_any
fn array_mentions(values: Option<&Vec<Bson>>, subjects: &BTreeSet<String>) -> bool {
    values.is_some_and(|values| {
        let observations: Vec<_> = values
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .is_some_and(|subject| subjects.contains(subject))
            })
            .collect();
        observed_any(&observations)
    })
}

// formal: core — Read a single exact scalar identity. | BSON field | Preserve the literal field match and do not count a missing or malformed subject. | store::account_erasure::reference_content_rules::keep_reference
fn field_mentions(row: Option<&Document>, field: &str, subjects: &BTreeSet<String>) -> bool {
    row.and_then(|r| r.get_str(field).ok())
        .is_some_and(|subject| !keep_reference(subjects.contains(subject)))
}

// formal: core — Count both accepted Share subjects and the explicit audience. | BSON Share record | Keep both actual reference sources in the checked decision. | store::account_erasure::reference_content_rules::share_mentions_subject
fn share_mentions(row: Option<&Document>, subjects: &BTreeSet<String>) -> bool {
    let link = row.and_then(|r| r.get_document("link").ok());
    share_mentions_subject(
        array_mentions(
            link.and_then(|r| r.get_array("accepted_subjects").ok()),
            subjects,
        ),
        array_mentions(
            link.and_then(|r| r.get_document("audience").ok())
                .and_then(|r| r.get_array("subjects").ok()),
            subjects,
        ),
    )
}

// formal: core — Count retained document recipients, shares, comments and receipt comments. | BSON document or audit | Observe each exact source, preserving the existing record-before-audit choice. | store::account_erasure::reference_content_rules::document_mentions_subject
fn document_mentions(row: &Document, subjects: &BTreeSet<String>) -> bool {
    let recipients = array_mentions(row.get_array("recipient_subjects").ok(), subjects);
    let Some(record) = row
        .get_document("record")
        .or_else(|_| row.get_document("audit"))
        .ok()
    else {
        return document_mentions_subject(recipients, false, false, false);
    };
    let observe = |field, subject_field| {
        record.get_array(field).ok().is_some_and(|values| {
            let observations: Vec<_> = values
                .iter()
                .map(|value| field_mentions(value.as_document(), subject_field, subjects))
                .collect();
            observed_any(&observations)
        })
    };
    let shares = observe("shares", "subject");
    let comments = observe("comments", "author_subject");
    let receipt_comments = record
        .get_document("receipts")
        .ok()
        .is_some_and(|receipts| {
            let observations: Vec<_> = receipts
                .values()
                .map(|value| {
                    field_mentions(
                        value
                            .as_document()
                            .and_then(|r| r.get_document("outcome").ok())
                            .and_then(|r| r.get_document("comment").ok()),
                        "author_subject",
                        subjects,
                    )
                })
                .collect();
            observed_any(&observations)
        });
    document_mentions_subject(recipients, shares, comments, receipt_comments)
}

// formal: core — Redact only the cohort's document references. | Document codec and MongoDB | Keep every outside-cohort share and comment, mask an erased receipt comment and preserve the original CAS. | store::account_erasure::reference_content_rules::keep_reference
async fn document(
    db: &Database,
    row: &Document,
    subjects: &BTreeSet<String>,
) -> Result<Redaction, Error> {
    let deleted = crate::document_artifacts::deletion::decode_audit(row)
        .map_err(|_| Error::InvalidRecord("cma_document_artifacts"))?;
    let (tombstone, mut record) = match deleted {
        Some((tombstone, audit)) => (Some(tombstone), audit),
        None => (
            None,
            crate::document_artifacts::decode_record(row)
                .map_err(|_| Error::InvalidRecord("cma_document_artifacts"))?,
        ),
    };
    let expected = record.metadata.revision;
    record
        .shares
        .retain(|s| keep_reference(subjects.contains(&s.subject)));
    record
        .comments
        .retain(|c| keep_reference(subjects.contains(&c.author_subject)));
    for receipt in record.receipts.values_mut() {
        if let Some(comment) = receipt
            .outcome
            .comment
            .as_mut()
            .filter(|c| !keep_reference(subjects.contains(&c.author_subject)))
        {
            comment.author_subject = layer2_core::DELETED_ACCOUNT_SUBJECT.into();
            comment.body.clear();
        }
    }
    if let Some(tombstone) = tombstone {
        let replacement = crate::document_artifacts::deletion::encode(&tombstone, &record)
            .map_err(|_| Error::InvalidRecord("cma_document_artifacts"))?;
        let result = majority_collection::<Document>(db, "cma_document_artifacts")
            .replace_one(doc! {"_id": &row["_id"], "document_schema_version": &row["document_schema_version"], "deletion": &row["deletion"], "audit": &row["audit"]}, replacement)
            .await?;
        return Ok(outcome(result.matched_count == 1));
    }
    record.metadata.revision = expected
        .checked_add(1)
        .ok_or(Error::InvalidRecord("cma_document_artifacts"))?;
    let store = crate::document_artifacts::document_store(db.clone());
    match store.compare_exchange(expected, &record).await {
        Ok(changed) => Ok(outcome(changed)),
        Err(DocumentError::Unavailable) => {
            Err(Error::Store("document redaction unavailable".into()))
        }
        Err(_) => Err(Error::InvalidRecord("cma_document_artifacts")),
    }
}

// formal: core — Revoke a changed explicit Share once its audience empties. | Share data and timestamp decoder | Keep retained subjects, preserve any existing revocation and use the original timestamp selected by the rule. | store::account_erasure::reference_rules::share_revocation_timestamp
pub(super) fn remove_subjects(
    share: &mut ResourceShare,
    subjects: &BTreeSet<String>,
    at: &str,
) -> bool {
    let Some(link) = &mut share.link else {
        return false;
    };
    let old = link.accepted_subjects.len();
    link.accepted_subjects
        .retain(|s| !subjects.contains(s.as_str()));
    let mut changed = old != link.accepted_subjects.len();
    if let AgentShareAudience::Users { subjects: audience } = &mut link.audience {
        let old = audience.len();
        audience.retain(|s| !subjects.contains(s.as_str()));
        changed |= old != audience.len();
        let revoke = share_revocation_timestamp(
            changed,
            audience.is_empty(),
            share.revoked_at.is_some(),
            layer2_core::seconds_from_rfc3339(at),
            layer2_core::seconds_from_rfc3339(&share.created_at),
        );
        match revoke {
            ShareRevocation::Preserve => {}
            ShareRevocation::AtObservation => share.revoked_at = Some(at.into()),
            ShareRevocation::AtCreation => share.revoked_at = Some(share.created_at.clone()),
        }
    }
    changed
}
async fn share(
    db: &Database,
    row: &Document,
    subjects: &BTreeSet<String>,
    now: &str,
) -> Result<Redaction, Error> {
    let sandbox = SandboxId(
        row.get_str("sandbox_id")
            .map_err(|_| Error::InvalidRecord("resource_shares"))?
            .into(),
    );
    let mut share =
        records::read_share(&sandbox, row).map_err(|_| Error::InvalidRecord("resource_shares"))?;
    if !remove_subjects(&mut share, subjects, now) {
        return Ok(Redaction::Unchanged);
    }
    let revision = share.revision;
    share.revision = revision
        .checked_add(1)
        .ok_or(Error::InvalidRecord("resource_shares"))?;
    let encoded = records::share_document(&sandbox, &share)
        .map_err(|_| Error::InvalidRecord("resource_shares"))?;
    let mut previous = share.clone();
    previous.revision = revision;
    if !share_policy::reserve(db, &sandbox, &previous).await? {
        return Ok(Redaction::Conflict);
    }
    let mut replacement = row.clone();
    replacement.extend(encoded);
    let result = majority_collection::<Document>(db, "resource_shares")
        .replace_one(
            doc! {"_id":&share.id,"$expr":{"$eq":["$$ROOT",{"$literal":row.clone()}]}},
            replacement,
        )
        .await?;
    Ok(outcome(result.matched_count == 1))
}
async fn receipt(
    db: &Database,
    row: &Document,
    subjects: &BTreeSet<String>,
) -> Result<Redaction, Error> {
    let mut receipt =
        records::read_receipt(row).map_err(|_| Error::InvalidRecord("resource_share_commands"))?;
    if !remove_subjects(&mut receipt.share, subjects, &receipt.at.clone()) {
        return Ok(Redaction::Unchanged);
    }
    let encoded = records::receipt_document(&receipt)
        .map_err(|_| Error::InvalidRecord("resource_share_commands"))?;
    let mut replacement = row.clone();
    replacement.extend(encoded);
    let (filter, next) = immutable_cas(row, "resource_share_commands")?;
    replacement.insert("mutation_version", next);
    let result = majority_collection::<Document>(db, "resource_share_commands")
        .replace_one(filter, replacement)
        .await?;
    Ok(outcome(result.matched_count == 1))
}
async fn trigger_revision(db: &Database, row: &Document) -> Result<Redaction, Error> {
    let stored = crate::store::trigger_definitions::documents::read_revision(row)
        .map_err(|_| Error::InvalidRecord("trigger_definition_revisions"))?;
    let mut revision = stored.revision;
    revision.erase_publisher();
    revision
        .validate()
        .map_err(|_| Error::InvalidRecord("trigger_definition_revisions"))?;
    let (filter, next) = immutable_cas(row, "trigger_definition_revisions")?;
    let mut replacement = row.clone();
    replacement.insert(
        "record",
        bson::serialize_to_bson(&revision)
            .map_err(|_| Error::InvalidRecord("trigger_definition_revisions"))?,
    );
    replacement.insert("owner", layer2_core::DELETED_ACCOUNT_SUBJECT);
    for field in [
        "sandbox_profile_id",
        "workspace_profile_id",
        "agent_profile_id",
    ] {
        replacement.insert(field, "");
    }
    replacement.insert("mutation_version", next);
    let result = majority_collection::<Document>(db, "trigger_definition_revisions")
        .replace_one(filter, replacement)
        .await?;
    Ok(outcome(result.matched_count == 1))
}
fn immutable_cas(row: &Document, collection: &'static str) -> Result<(Document, i64), Error> {
    let mut filter = row.clone();
    let current = if row.contains_key("mutation_version") {
        row.get_i64("mutation_version")
            .ok()
            .filter(|n| *n > 0)
            .ok_or(Error::InvalidRecord(collection))?
    } else {
        filter.insert("mutation_version", doc! {"$exists":false});
        0
    };
    if let Some(record) = row.get("record") {
        filter.insert("record", doc! {"$eq":record.clone()});
    }
    Ok((
        filter,
        current
            .checked_add(1)
            .ok_or(Error::InvalidRecord(collection))?,
    ))
}
// formal: core — Look for actual budget owners and settings change actors. | BSON settings and attribution metadata | Test all recorded owner and actor fields as exact scalars in the active cohort. | store::account_erasure::residue_rules::observed_any
pub(super) fn settings_mentions(row: &Document, subjects: &BTreeSet<String>) -> bool {
    let owners = row
        .get_document("settings")
        .ok()
        .and_then(|settings| settings.get_document("model_budget").ok())
        .and_then(|budget| budget.get_array("owners").ok())
        .is_some_and(|owners| {
            let observations: Vec<_> = owners
                .iter()
                .map(|row| field_mentions(row.as_document(), "owner", subjects))
                .collect();
            observed_any(&observations)
        });
    let actors = row
        .get_document("setting_changes")
        .ok()
        .and_then(|metadata| metadata.get_document("entries").ok())
        .is_some_and(|entries| {
            let observations: Vec<_> = entries
                .values()
                .map(|row| field_mentions(row.as_document(), "actor", subjects))
                .collect();
            observed_any(&observations)
        });
    observed_any(&[owners, actors])
}

// formal: core — Remove cohort-owned budget policies and their exact change attributions. | Platform settings codec and MongoDB | Preserve the budget when another policy remains, and drop only changed field receipts or the cohort's own attribution. | store::account_erasure::reference_content_rules::budget_enabled_after_redaction
async fn settings(
    db: &Database,
    row: &Document,
    subjects: &BTreeSet<String>,
) -> Result<Redaction, Error> {
    const NAME: &str = "platform_settings";
    let mut settings: layer2_core::PlatformSettings = bson::deserialize_from_document(
        row.get_document("settings")
            .map_err(|_| Error::InvalidRecord(NAME))?
            .clone(),
    )
    .map_err(|_| Error::InvalidRecord(NAME))?;
    settings
        .validate()
        .map_err(|_| Error::InvalidRecord(NAME))?;
    let owner_count = settings.model_budget.owners.len();
    let was_enabled = settings.model_budget.enabled;
    settings
        .model_budget
        .owners
        .retain(|policy| keep_reference(subjects.contains(policy.owner.as_str())));
    let owners_changed = settings.model_budget.owners.len() != owner_count;
    settings.model_budget.enabled = budget_enabled_after_redaction(
        was_enabled,
        owners_changed,
        settings.model_budget.default_policy.is_some(),
        settings.model_budget.owners.len(),
    );
    settings
        .validate()
        .map_err(|_| Error::InvalidRecord(NAME))?;
    let current = row
        .get_i64("revision")
        .ok()
        .filter(|n| *n > 0)
        .ok_or(Error::InvalidRecord(NAME))?;
    if row.get_str("_id").ok() != Some("platform")
        || row.get_i64("document_schema_version").ok() != Some(1)
    {
        return Err(Error::InvalidRecord(NAME));
    }
    let mut replacement = row.clone();
    let next = current.checked_add(1).ok_or(Error::InvalidRecord(NAME))?;
    replacement.insert("revision", next);
    if let Ok(metadata) = replacement.get_document_mut("setting_changes") {
        if let Ok(entries) = metadata.get_document_mut("entries") {
            let erased: Vec<_> = entries
                .iter()
                .filter(|(key, value)| {
                    settings_entry_removed(
                        key,
                        field_mentions(value.as_document(), "actor", subjects),
                        owners_changed,
                        was_enabled != settings.model_budget.enabled,
                    )
                })
                .map(|(key, _)| key.clone())
                .collect();
            for key in erased {
                entries.remove(key);
            }
        }
        if metadata.get_i64("coverage_revision").ok() == Some(current) {
            metadata.insert("coverage_revision", next);
        }
    }
    replacement.insert(
        "settings",
        bson::serialize_to_bson(&settings).map_err(|_| Error::InvalidRecord(NAME))?,
    );
    let result = majority_collection::<Document>(db, NAME)
        .replace_one(
            doc! {"_id":"platform","document_schema_version":1_i64,"revision":current},
            replacement,
        )
        .await?;
    Ok(outcome(result.matched_count == 1))
}
fn outcome(changed: bool) -> Redaction {
    if changed {
        Redaction::Updated
    } else {
        Redaction::Conflict
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redaction_of_the_last_recipient_preserves_the_creation_bound() {
        for (observed, created, expected) in [
            (Some(8), Some(9), ShareRevocation::AtCreation),
            (Some(9), Some(9), ShareRevocation::AtObservation),
            (Some(10), Some(9), ShareRevocation::AtObservation),
            (None, Some(9), ShareRevocation::AtCreation),
            (Some(9), None, ShareRevocation::AtCreation),
        ] {
            assert_eq!(
                share_revocation_timestamp(true, true, false, observed, created),
                expected
            );
        }
        for (changed, empty, revoked) in [
            (false, true, false),
            (true, false, false),
            (true, true, true),
        ] {
            assert_eq!(
                share_revocation_timestamp(changed, empty, revoked, Some(9), Some(9)),
                ShareRevocation::Preserve,
            );
        }
    }

    #[test]
    fn reference_content_uses_exact_retained_fields() {
        let subjects = BTreeSet::from(["erased".into()]);
        assert_eq!(
            route_for_row("agent_log_gates", &doc! {}, &subjects),
            ContentRoute::Gate
        );
        assert_eq!(
            route_for_row("cma_document_artifacts", &doc! {}, &subjects),
            ContentRoute::Unchanged
        );
        let outer = doc! {"accepted_subjects":["erased"]};
        assert_eq!(
            route_for_row("resource_shares", &outer, &subjects),
            ContentRoute::Share
        );
        assert_eq!(
            route_for_row("resource_share_commands", &outer, &subjects),
            ContentRoute::Unchanged
        );
        assert_eq!(
            route_for_row("resource_shares_extra", &outer, &subjects),
            ContentRoute::Unchanged
        );
        assert_eq!(
            content_route("resource_share_commands"),
            ContentRoute::ShareReceipt
        );
        assert_eq!(
            content_route("resource_shares_extra"),
            ContentRoute::Unchanged
        );
        assert!(share_mentions(
            Some(&doc! {"link":{"accepted_subjects":["other", "erased"]}}),
            &subjects,
        ));
        assert!(share_mentions(
            Some(&doc! {"link":{"audience":{"subjects":["other", "erased"]}}}),
            &subjects,
        ));
        assert!(!share_mentions(
            Some(&doc! {"link":{"audience":{"subjects":[["erased"], "ERASED"]}}}),
            &subjects,
        ));
        for row in [
            doc! {"recipient_subjects":["other", "erased"]},
            doc! {"record":{"shares":[{"subject":"other"}, {"subject":"erased"}]}},
            doc! {"audit":{"comments":[{"author_subject":"other"}, {"author_subject":"erased"}]}},
            doc! {"audit":{"receipts":{
                "kept":{"outcome":{"comment":{"author_subject":"other"}}},
                "last":{"outcome":{"comment":{"author_subject":"erased"}}},
            }}},
        ] {
            assert!(document_mentions(&row, &subjects), "{row:?}");
        }
        assert!(!document_mentions(
            &doc! {"record":{}, "audit":{"comments":[{"author_subject":"erased"}]}},
            &subjects,
        ));
    }

    #[test]
    fn reference_content_keeps_foreign_rows_and_exact_settings_changes() {
        let subjects = BTreeSet::from(["erased".into()]);
        assert!(settings_mentions(
            &doc! {"settings":{"model_budget":{"owners":[{"owner":"other"}, {"owner":"erased"}]}}},
            &subjects,
        ));
        assert!(settings_mentions(
            &doc! {"setting_changes":{"entries":{"first":{"actor":"other"}, "last":{"actor":"erased"}}}},
            &subjects,
        ));
        assert!(!settings_mentions(
            &doc! {"setting_changes":{"entries":{"last":{"actor":["erased"]}}}},
            &subjects,
        ));
        assert!(!keep_reference(true));
        assert!(keep_reference(false));
        assert!(!budget_enabled_after_redaction(true, true, false, 0));
        assert!(budget_enabled_after_redaction(true, true, true, 0));
        assert!(budget_enabled_after_redaction(true, true, false, 1));
        assert!(settings_entry_removed(
            "owner_overrides",
            false,
            true,
            false
        ));
        assert!(settings_entry_removed("spend_controls", false, false, true));
        assert!(settings_entry_removed("foreign_field", true, false, false));
        assert!(!settings_entry_removed("foreign_field", false, true, true));
    }
}
