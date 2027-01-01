//! Classify durable inventory in bounded pages before charging personal capacity.
use super::{Context, Error, Set, MAX_IDS, PAGE};
use crate::store::account_erasure::ownership_rules::{
    candidate_lineage_read, empty_candidate_lineage, empty_carrier_custody,
    inventory_root_protection, inventory_root_reads, live_owner_read, owner_protection,
    protect_candidates_in_order, remember_carrier, retain_candidate_lineage, sidecar_owner_read,
    unprotected_root_ids, CandidateLineage, CandidateLineageKind, CandidateLineageRead,
    CandidateProtection, CarrierCustody, LiveOwnerRead, RootId, RootProtection, SidecarCandidate,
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

struct Candidate {
    custody: CarrierCustody,
    seed_sandbox_root: bool,
    lineage: CandidateLineage,
}

// formal: no decision — Open the checked carrier and lineage state with the supplied root seed.
fn empty_candidate(seed_sandbox_root: bool) -> Candidate {
    Candidate {
        custody: empty_carrier_custody(),
        seed_sandbox_root,
        lineage: empty_candidate_lineage(),
    }
}

// formal: core — Return observed Sandbox lineage and the candidate identity when its checked plan seeds a root. | HashSet | The seed does not become a lineage edge. | store::account_erasure::ownership_rules::candidate_lineage_read
fn candidate_roots<'a>(id: &'a str, candidate: &'a Candidate) -> impl Iterator<Item = &'a str> {
    candidate
        .seed_sandbox_root
        .then_some(id)
        .into_iter()
        .chain(candidate.lineage.sandboxes.iter().map(String::as_str))
}

// formal: core — Forward every retained lineage ID with its original resource family. | HashSet | Context protection is set insertion. | store::account_erasure::ownership_rules::retain_candidate_lineage
fn candidate_lineage_ids(lineage: &CandidateLineage) -> impl Iterator<Item = (Set, &str)> {
    lineage
        .sandboxes
        .iter()
        .map(|id| (Set::Sandboxes, id.as_str()))
        .chain(
            lineage
                .workspaces
                .iter()
                .map(|id| (Set::Workspaces, id.as_str())),
        )
        .chain(
            lineage
                .worktrees
                .iter()
                .map(|id| (Set::Worktrees, id.as_str())),
        )
        .chain(lineage.agents.iter().map(|id| (Set::Agents, id.as_str())))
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

// formal: core — Run the checked live and sidecar reads, fold actual custody and lineage by candidate ID, then apply checked protection in map order. | MongoDB, BSON and BTreeMap | Preserve read order, first cursor error and exact stored-key lookup. | store::account_erasure::ownership_rules::protect_candidates_in_order
async fn classify(
    db: &Database,
    context: &mut Context,
    set: Set,
    ids: &BTreeSet<&str>,
) -> Result<(), Error> {
    let read = live_owner_read(set)
        .ok_or_else(|| Error::InvalidRecord("inventory class").attribute(&context.subject))?;
    let ids: Vec<_> = ids.iter().copied().collect();
    let lineage = candidate_lineage_read(set);
    let mut candidates: BTreeMap<_, _> = ids
        .iter()
        .map(|id| ((*id).to_owned(), empty_candidate(lineage.seed_sandbox_root)))
        .collect();
    let mut present = BTreeSet::new();
    let mut rows = majority_collection::<Document>(db, read.collection)
        .find(doc! {"_id":{"$in":&ids}})
        .projection(projection(&lineage))
        .batch_size(PAGE as u32)
        .await?;
    while let Some(row) = rows.try_next().await? {
        let id = row
            .get_str("_id")
            .map_err(|_| Error::InvalidRecord(read.collection).attribute(&context.subject))?;
        present.insert(id.to_owned());
        if let Some(candidate) = candidates.get_mut(id) {
            let owners = live_owners(&row, &read);
            let foreign = owner_protection(&context.subject, &owners, read.require_owner);
            observe(candidate, &row, &lineage, foreign, None);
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
            .projection(projection(&lineage))
            .batch_size(PAGE as u32)
            .await?;
        while let Some(row) = rows.try_next().await? {
            for id in sidecar_keys(&row, &read.ids) {
                if let Some(candidate) = candidates.get_mut(id) {
                    let owners = strings(&row, read.owner_path);
                    let foreign = owner_protection(&context.subject, &owners, false);
                    let kind = super::value(&row, read.kind_path).and_then(|value| value.as_str());
                    observe(candidate, &row, &lineage, foreign, kind);
                }
            }
        }
    }
    protect_roots(db, context, &candidates).await?;
    protect_candidates(context, set, candidates);
    Ok(())
}

// formal: core — Apply the checked candidate verdicts in map order. | BTreeMap and BTreeSet | Build root indexes from the actual candidate roots and replay the checked effects on the original identities. | store::account_erasure::ownership_rules::protect_candidates_in_order
fn protect_candidates(context: &mut Context, set: Set, candidates: BTreeMap<String, Candidate>) {
    let verdicts = {
        let roots: BTreeSet<_> = candidates
            .iter()
            .flat_map(|(id, candidate)| candidate_roots(id, candidate))
            .collect();
        let root_slots: BTreeMap<_, _> = roots
            .iter()
            .copied()
            .enumerate()
            .map(|(slot, id)| (id, slot))
            .collect();
        let initially_protected = roots
            .iter()
            .map(|id| context.protected.contains(*id))
            .collect();
        let planned: Vec<_> = candidates
            .iter()
            .map(|(id, candidate)| CandidateProtection {
                custody: &candidate.custody,
                root_slots: candidate_roots(id, candidate)
                    .map(|root| root_slots[root])
                    .collect(),
                protected_slots: std::iter::once(id.as_str())
                    .chain(candidate_lineage_ids(&candidate.lineage).map(|(_, id)| id))
                    .filter_map(|id| root_slots.get(id).copied())
                    .collect(),
            })
            .collect();
        protect_candidates_in_order(initially_protected, &planned)
    };

    for ((id, candidate), protect) in candidates.into_iter().zip(verdicts) {
        if protect {
            context.protect(set, &id);
            for (kind, id) in candidate_lineage_ids(&candidate.lineage) {
                context.protect(kind, id);
            }
        }
    }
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

// formal: core — Fold the actual owner evidence and every ID extracted through a checked lineage path. | BSON | Forward the complete ordered extraction to the checked accumulator for its resource family. | store::account_erasure::ownership_rules::retain_candidate_lineage
fn observe(
    candidate: &mut Candidate,
    row: &Document,
    read: &CandidateLineageRead,
    foreign: bool,
    sidecar_kind: Option<&str>,
) {
    remember_carrier(&mut candidate.custody, foreign, sidecar_kind);
    for path in read.sandbox_paths {
        retain_candidate_lineage(
            &mut candidate.lineage,
            CandidateLineageKind::Sandbox,
            &strings(row, path),
        );
    }
    for (kind, path) in read.related_paths {
        retain_candidate_lineage(&mut candidate.lineage, kind, &strings(row, path));
    }
}

#[cfg(test)]
#[test]
fn candidate_lineage_projection_preserves_live_and_sidecar_ids() {
    let read = candidate_lineage_read(Set::Sandboxes);
    let fields = projection(&read);
    assert_eq!(
        fields.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "owner",
            "owner_subject",
            "audit_owner_subject",
            "record.owner",
            "sandbox_id",
            "record.sandbox_id",
            "record.resolution.sandbox.id",
            "record.previous.sandbox_id",
            "workspace_id",
            "record.workspace_id",
            "worktree_id",
            "record.worktree_id",
            "agent_id",
            "record.agent_id",
            "binding_id",
            "record.binding_id",
        ],
    );

    let mut candidate = empty_candidate(read.seed_sandbox_root);
    let live = doc! {
        "sandbox_id": ["live-root", 7, "shared-root"],
        "workspace_id": "live-workspace",
        "agent_id": "shared-name",
        "record": {"resolution": {"sandbox": {"id": "resolved-root"}}},
    };
    observe(&mut candidate, &live, &read, false, None);
    let sidecar = doc! {
        "worktree_id": "same-family-id",
        "record": {
            "sandbox_id": "shared-root",
            "previous": {"sandbox_id": "older-root"},
            "workspace_id": "shared-name",
            "worktree_id": "same-family-id",
            "agent_id": "sidecar-agent",
            "owner": {"kind": "organization"},
        }
    };
    let sidecar_read = sidecar_owner_read(Set::Bindings, &[]).unwrap();
    let kind = super::value(&sidecar, sidecar_read.kind_path).and_then(|value| value.as_str());
    observe(&mut candidate, &sidecar, &read, false, kind);

    assert_eq!(
        candidate_roots("seed", &candidate).collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "seed",
            "live-root",
            "shared-root",
            "resolved-root",
            "older-root"
        ]),
    );
    assert_eq!(
        candidate_lineage_ids(&candidate.lineage).collect::<BTreeSet<_>>(),
        BTreeSet::from([
            (Set::Sandboxes, "live-root"),
            (Set::Sandboxes, "shared-root"),
            (Set::Sandboxes, "resolved-root"),
            (Set::Sandboxes, "older-root"),
            (Set::Workspaces, "live-workspace"),
            (Set::Workspaces, "shared-name"),
            (Set::Worktrees, "same-family-id"),
            (Set::Agents, "shared-name"),
            (Set::Agents, "sidecar-agent"),
        ]),
    );
}

#[cfg(test)]
#[test]
fn earlier_candidate_protection_applies_to_later_sandbox_roots() {
    let read = candidate_lineage_read(Set::Agents);
    let mut earlier = empty_candidate(false);
    let mut first = empty_candidate(false);
    let mut later = empty_candidate(false);
    observe(
        &mut earlier,
        &doc! {"sandbox_id": "retained-root", "record": {"worktree_id": "earlier-worktree"}},
        &read,
        false,
        None,
    );
    observe(
        &mut first,
        &doc! {"record": {"previous": {"sandbox_id": "retained-root"}}},
        &read,
        true,
        None,
    );
    observe(&mut first, &doc! {}, &read, false, None);
    observe(
        &mut later,
        &doc! {"sandbox_id": "retained-root", "record": {"worktree_id": "linked-worktree"}},
        &read,
        false,
        None,
    );
    let mut context = Context::default();
    let candidates = BTreeMap::from([
        ("0".to_owned(), earlier),
        ("a".to_owned(), first),
        ("b".to_owned(), later),
    ]);
    protect_candidates(&mut context, Set::Agents, candidates);
    assert_eq!(
        context.protected,
        BTreeSet::from([
            "a".to_owned(),
            "b".to_owned(),
            "linked-worktree".to_owned(),
            "retained-root".to_owned()
        ]),
    );
}

// formal: core — Read both checked root sources for exactly the distinct unprotected roots, then apply each checked row verdict. | MongoDB, BSON and BTreeSet | Preserve the sorted candidate IDs and the first invalid-row error. | store::account_erasure::ownership_rules::unprotected_root_ids
async fn protect_roots(
    db: &Database,
    context: &mut Context,
    candidates: &BTreeMap<String, Candidate>,
) -> Result<(), Error> {
    let roots: BTreeSet<_> = candidates
        .iter()
        .flat_map(|(id, candidate)| candidate_roots(id, candidate))
        .collect();
    let observations: Vec<_> = roots
        .into_iter()
        .map(|id| RootId {
            id: Some(id),
            protected: context.protected.contains(id),
        })
        .collect();
    let ids = unprotected_root_ids(&observations);
    if ids.is_empty() {
        return Ok(());
    }
    for (name, owner) in inventory_root_reads() {
        let mut rows = majority_collection::<Document>(db, name)
            .find(doc! {"_id":{"$in":&ids}})
            .projection(doc! {"owner":1,"owner_kind":1,"owner_subject":1})
            .batch_size(PAGE as u32)
            .await?;
        while let Some(row) = rows.try_next().await? {
            let id = row
                .get_str("_id")
                .map_err(|_| Error::InvalidRecord(name).attribute(&context.subject))?;
            match inventory_root_row(&context.subject, &row, owner) {
                RootProtection::Organization => {
                    context.protect(Set::Sandboxes, id);
                    context.organization_sandboxes.insert(id.to_owned());
                }
                RootProtection::Foreign => context.protect(Set::Sandboxes, id),
                RootProtection::Unprotected => {}
            }
        }
    }
    Ok(())
}

// formal: core — Pass the scalar organization tag and every string from the checked owner column to the root rule. | BSON | Preserve the existing scalar tag and owner-array extraction. | store::account_erasure::ownership_rules::inventory_root_protection
fn inventory_root_row(subject: &str, row: &Document, owner_path: &str) -> RootProtection {
    inventory_root_protection(
        subject,
        row.get_str("owner_kind").ok(),
        &strings(row, owner_path),
    )
}

#[cfg(test)]
#[test]
fn inventory_root_rows_keep_organization_and_all_projected_owners() {
    let [(_, policy_owner), (_, sandbox_owner)] = inventory_root_reads();
    let row = doc! {
        "owner_kind": "organization",
        "owner_subject": ["member", "another"],
    };
    assert!(matches!(
        inventory_root_row("member", &row, policy_owner),
        RootProtection::Organization,
    ));
    let row = doc! {
        "owner_kind": ["organization"],
        "owner_subject": ["member", "another"],
        "owner": "member",
    };
    assert!(matches!(
        inventory_root_row("member", &row, policy_owner),
        RootProtection::Foreign,
    ));
    assert!(matches!(
        inventory_root_row("member", &row, sandbox_owner),
        RootProtection::Unprotected,
    ));
}

// formal: no decision — Encode all checked owner, lineage and binding fields as the MongoDB projection.
fn projection(read: &CandidateLineageRead) -> Document {
    let mut fields = Document::new();
    for path in read
        .owner_fields
        .into_iter()
        .chain(read.sandbox_paths)
        .chain(read.related_paths.into_iter().map(|(_, path)| path))
        .chain(read.binding_fields)
    {
        fields.insert(path, 1);
    }
    fields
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
