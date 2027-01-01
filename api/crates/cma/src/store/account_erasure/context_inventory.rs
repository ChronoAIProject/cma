//! Classify durable inventory in bounded pages before charging personal capacity.
use super::{Context, Error, Set, MAX_IDS, PAGE};
use crate::store::account_erasure::ownership_rules::{
    live_owner_read, owner_protection, sidecar_owner_read, LiveOwnerRead, SidecarCandidate,
    SidecarIds,
};
use crate::store::durability::majority_collection;
use futures_util::TryStreamExt;
use layer2_core::account_deletion::ErasureInventory;
use mongodb::{
    bson::{doc, Document},
    Database,
};
use std::collections::{BTreeMap, BTreeSet};

const MAX_SNAPSHOT_BYTES: usize = 1024 * 1024;

#[derive(Default)]
struct Candidate {
    foreign: bool,
    roots: BTreeSet<String>,
    lineage: BTreeSet<(Set, String)>,
}

pub(super) async fn merge(
    db: &Database,
    context: &mut Context,
    inventory: &ErasureInventory,
) -> Result<bool, Error> {
    let mut changed = false;
    for (set, ids) in [
        (Set::Sandboxes, &inventory.sandboxes),
        (Set::Workspaces, &inventory.workspaces),
        (Set::Worktrees, &inventory.worktrees),
        (Set::Agents, &inventory.agents),
        (Set::Launches, &inventory.launches),
        (Set::Bindings, &inventory.bindings),
        (Set::Triggers, &inventory.triggers),
        (Set::Documents, &inventory.documents),
    ] {
        for page in ids.chunks(PAGE as usize) {
            let ids: BTreeSet<_> = page
                .iter()
                .filter(|id| {
                    !context.protected.contains(*id)
                        && !context
                            .sets
                            .get(&set)
                            .is_some_and(|known| known.contains(*id))
                })
                .map(String::as_str)
                .collect();
            if ids.is_empty() {
                continue;
            }
            for id in &ids {
                if id.is_empty() || id.len() > 4096 {
                    return Err(Error::InvalidRecord("historical resource identity")
                        .attribute(&context.subject));
                }
            }
            classify(db, context, set, &ids).await?;
            for id in ids {
                if !context.protected.contains(id) {
                    context.add(set, id)?;
                    changed = true;
                }
            }
            context.bounds()?;
        }
    }
    Ok(changed)
}

// formal: open — Live and sidecar reads use checked plans. Prove the retained owner and root join.
async fn classify(
    db: &Database,
    context: &mut Context,
    set: Set,
    ids: &BTreeSet<&str>,
) -> Result<(), Error> {
    let read = live_owner_read(set)
        .ok_or_else(|| Error::InvalidRecord("inventory class").attribute(&context.subject))?;
    let ids: Vec<_> = ids.iter().copied().collect();
    let mut candidates: BTreeMap<_, _> = ids
        .iter()
        .map(|id| ((*id).to_owned(), Candidate::default()))
        .collect();
    if set == Set::Sandboxes {
        for (id, candidate) in &mut candidates {
            candidate.roots.insert(id.clone());
        }
    }
    let mut present = BTreeSet::new();
    let mut rows = majority_collection::<Document>(db, read.collection)
        .find(doc! {"_id":{"$in":&ids}})
        .projection(projection())
        .batch_size(PAGE as u32)
        .await?;
    while let Some(row) = rows.try_next().await? {
        let id = row
            .get_str("_id")
            .map_err(|_| Error::InvalidRecord(read.collection).attribute(&context.subject))?;
        present.insert(id.to_owned());
        if let Some(candidate) = candidates.get_mut(id) {
            let owners = live_owners(&row, &read);
            observe(
                candidate,
                &row,
                &owners,
                read.require_owner,
                &context.subject,
            );
        }
    }
    let observed: Vec<_> = ids
        .iter()
        .map(|id| SidecarCandidate {
            id,
            has_live_record: present.contains(*id),
        })
        .collect();
    if let Some(read) = sidecar_owner_read(set, &observed) {
        let mut rows = majority_collection::<Document>(db, read.collection)
            .find(sidecar_filter(&read.ids, &ids))
            .projection(projection())
            .batch_size(PAGE as u32)
            .await?;
        while let Some(row) = rows.try_next().await? {
            for id in sidecar_keys(&row, &read.ids) {
                if let Some(candidate) = candidates.get_mut(id) {
                    let owners = strings(&row, read.owner_path);
                    observe(candidate, &row, &owners, false, &context.subject);
                    candidate.foreign |= super::value(&row, "record.owner.kind")
                        .and_then(|value| value.as_str())
                        == Some("organization");
                }
            }
        }
    }
    protect_roots(db, context, &candidates).await?;
    for (id, candidate) in candidates {
        if candidate.foreign
            || candidate
                .roots
                .iter()
                .any(|id| context.protected.contains(id))
        {
            context.protect(set, &id);
            for (kind, id) in candidate.lineage {
                context.protect(kind, &id);
            }
        }
    }
    Ok(())
}

fn strings<'a>(row: &'a Document, path: &str) -> Vec<&'a str> {
    super::super::selectors::strings(row, path)
}

// formal: no decision — Encode the checked sidecar identity scope as its corresponding BSON query.
pub(super) fn sidecar_filter(ids: &SidecarIds<'_>, requested: &[&str]) -> Document {
    match ids {
        SidecarIds::Missing { field, ids } => {
            let ids: Vec<_> = ids.iter().flatten().copied().collect();
            doc! {(*field): {"$in": ids}}
        }
        SidecarIds::Requested { field } => doc! {(*field): {"$in": requested}},
        SidecarIds::Either { primary, secondary } => {
            doc! {"$or": [{(*primary): {"$in": requested}}, {(*secondary): {"$in": requested}}]}
        }
    }
}

// formal: no decision — Forward each identity observed in the sidecar columns supplied by the read plan.
pub(super) fn sidecar_keys<'a>(row: &'a Document, ids: &SidecarIds<'_>) -> Vec<&'a str> {
    match ids {
        SidecarIds::Missing { field, .. } | SidecarIds::Requested { field } => strings(row, field),
        SidecarIds::Either { primary, secondary } => {
            let mut keys = strings(row, primary);
            keys.extend(strings(row, secondary));
            keys
        }
    }
}

// formal: no decision — Forward every string from the primary and optional audit paths supplied by the checked read plan.
pub(super) fn live_owners<'a>(row: &'a Document, read: &LiveOwnerRead) -> Vec<&'a str> {
    std::iter::once(read.owner_path)
        .chain(read.audit_owner_path)
        .flat_map(|path| strings(row, path))
        .collect()
}

#[cfg(test)]
#[test]
fn live_owner_projection_reads_document_audit_and_nested_binding_owners() {
    let row = doc! {
        "owner_subject": "person",
        "audit_owner_subject": ["audit-one", "audit-two"],
        "owner": "unrelated",
        "record": {"owner": "binding-owner"},
    };
    let document = live_owner_read(Set::Documents).unwrap();
    let binding = live_owner_read(Set::Bindings).unwrap();
    assert_eq!(
        live_owners(&row, &document),
        ["person", "audit-one", "audit-two"]
    );
    assert_eq!(live_owners(&row, &binding), ["binding-owner"]);
    assert!(owner_protection(
        "person",
        &live_owners(&row, &document),
        document.require_owner
    ));
    assert!(owner_protection(
        "person",
        &live_owners(&doc! {"owner": "person"}, &binding),
        binding.require_owner
    ));
}

#[cfg(test)]
#[test]
fn sidecar_queries_keep_missing_agents_and_both_binding_id_columns() {
    let agents = [
        SidecarCandidate {
            id: "agent-a",
            has_live_record: false,
        },
        SidecarCandidate {
            id: "agent-b",
            has_live_record: true,
        },
        SidecarCandidate {
            id: "agent-c",
            has_live_record: false,
        },
    ];
    let provenance = sidecar_owner_read(Set::Agents, &agents).unwrap();
    assert_eq!(
        sidecar_filter(&provenance.ids, &["agent-a", "agent-b", "agent-c"]),
        doc! {"_id": {"$in": ["agent-a", "agent-c"]}},
    );
    let bindings = sidecar_owner_read(Set::Bindings, &[]).unwrap();
    assert_eq!(
        sidecar_filter(&bindings.ids, &["binding-a", "binding-b"]),
        doc! {"$or": [
            {"binding_id": {"$in": ["binding-a", "binding-b"]}},
            {"record.binding_id": {"$in": ["binding-a", "binding-b"]}},
        ]},
    );
    let row = doc! {"binding_id": "binding-a", "record": {"binding_id": "binding-b"}};
    assert_eq!(
        sidecar_keys(&row, &bindings.ids),
        ["binding-a", "binding-b"]
    );
}

// formal: open — The checked owner result is retained. Prove the accumulated carrier, lineage and Sandbox root selection.
fn observe(
    candidate: &mut Candidate,
    row: &Document,
    owners: &[&str],
    require_owner: bool,
    subject: &str,
) {
    candidate.foreign |= owner_protection(subject, owners, require_owner);
    for (set, path) in [
        (Set::Sandboxes, "sandbox_id"),
        (Set::Sandboxes, "record.sandbox_id"),
        (Set::Sandboxes, "record.resolution.sandbox.id"),
        (Set::Sandboxes, "record.previous.sandbox_id"),
        (Set::Workspaces, "workspace_id"),
        (Set::Workspaces, "record.workspace_id"),
        (Set::Worktrees, "worktree_id"),
        (Set::Worktrees, "record.worktree_id"),
        (Set::Agents, "agent_id"),
        (Set::Agents, "record.agent_id"),
    ] {
        for id in strings(row, path) {
            candidate.lineage.insert((set, id.to_owned()));
            if set == Set::Sandboxes {
                candidate.roots.insert(id.to_owned());
            }
        }
    }
}

async fn protect_roots(
    db: &Database,
    context: &mut Context,
    candidates: &BTreeMap<String, Candidate>,
) -> Result<(), Error> {
    let ids: BTreeSet<_> = candidates
        .values()
        .flat_map(|candidate| &candidate.roots)
        .filter(|id| !context.protected.contains(*id))
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let ids: Vec<_> = ids.into_iter().collect();
    for (name, owner) in [
        ("resource_policies", "owner_subject"),
        ("sandboxes", "owner"),
    ] {
        let mut rows = majority_collection::<Document>(db, name)
            .find(doc! {"_id":{"$in":&ids}})
            .projection(doc! {"owner":1,"owner_kind":1,"owner_subject":1})
            .batch_size(PAGE as u32)
            .await?;
        while let Some(row) = rows.try_next().await? {
            let id = row
                .get_str("_id")
                .map_err(|_| Error::InvalidRecord(name).attribute(&context.subject))?;
            let organization = row.get_str("owner_kind").ok() == Some("organization");
            if organization
                || strings(&row, owner)
                    .iter()
                    .any(|owner| *owner != context.subject)
            {
                context.protect(Set::Sandboxes, id);
                if organization {
                    context.organization_sandboxes.insert(id.to_owned());
                }
            }
        }
    }
    Ok(())
}

fn projection() -> Document {
    doc! {"owner":1,"owner_subject":1,"audit_owner_subject":1,"record.owner":1,"sandbox_id":1,
    "record.sandbox_id":1,"record.resolution.sandbox.id":1,"record.previous.sandbox_id":1,
    "workspace_id":1,"record.workspace_id":1,"worktree_id":1,"record.worktree_id":1,
    "agent_id":1,"record.agent_id":1,"binding_id":1,"record.binding_id":1}
}

pub(super) async fn rows(
    db: &Database,
    name: &str,
    filter: Document,
    subject: &str,
) -> Result<Vec<Document>, Error> {
    let collection = majority_collection::<Document>(db, name);
    // One streaming cursor follows the selector index. There is no repeated
    // _id sort or hint that could scan other tenants on every refresh.
    let query = collection.find(filter).batch_size(PAGE as u32)
        .projection(doc! {"_id":1,"sandbox_id":1,"workspace_id":1,"worktree_id":1,
            "owner":1,"owner_kind":1,"owner_subject":1,"audit_owner_subject":1,"record.owner":1,"record.sandbox_id":1,
            "binding_id":1,"record.binding_id":1,"record.agent_id":1,"record.workspace_id":1,"record.worktree_id":1});
    let mut cursor = query.await?;
    let mut result = Vec::new();
    let mut bytes = 0_usize;
    while let Some(row) = cursor.try_next().await? {
        bytes += mongodb::bson::serialize_to_vec(&row)
            .map_err(|_| Error::InvalidRecord("ownership snapshot"))?
            .len();
        if result.len() >= MAX_IDS || bytes > MAX_SNAPSHOT_BYTES {
            return Err(Error::capacity(
                subject,
                "ownership snapshot bytes",
                MAX_SNAPSHOT_BYTES,
            ));
        }
        result.push(row);
    }
    Ok(result)
}
