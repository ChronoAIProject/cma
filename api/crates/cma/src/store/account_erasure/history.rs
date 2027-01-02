//! Audited durable ownership sources that outlive ordinary Sandbox purges.
use super::super::ownership_rules::{
    admit_history_row, history_field_action, history_page_roots, history_parent_protection,
    history_root_read, inventory_root_reads, match_history_row, HistoryAttribution,
    HistoryAttributionRead, HistoryFieldAction, HistoryMatch, HistoryPageRoots, HistoryPageRow,
    HistoryRootRead, RootProtection,
};
use super::super::selectors::strings;
use super::{Context, Error, Set, PAGE};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    Database,
};
#[cfg(test)]
use std::collections::BTreeSet;

#[path = "history_activity.rs"]
mod activity;

struct Source {
    collection: &'static str,
    owner: &'static str,
    ids: &'static [(Set, &'static str)],
}
macro_rules! source {
    ($name:literal, $owner:literal, $($set:ident => $path:literal),+ $(,)?) => {
        Source { collection: $name, owner: $owner, ids: &[$((Set::$set, $path)),+] }
    };
}
const SOURCES: &[Source] = &[
    source!("resource_policies", "owner_subject", Sandboxes => "_id"),
    source!("sandbox_usage", "owner", Sandboxes => "_id"),
    source!("sandbox_usage_events", "owner", Sandboxes => "sandbox_id"),
    source!("sandbox_billing_state", "owner_id", Sandboxes => "_id"),
    source!("agent_creation_provenance", "record.owner.subject", Agents => "_id",
        Sandboxes => "record.sandbox_id", Workspaces => "record.workspace_id", Worktrees => "record.worktree_id"),
    source!("agent_lifecycle_operations", "owner", Sandboxes => "sandbox_id", Agents => "agent_id",
        Sandboxes => "input.request.sandbox_id", Workspaces => "input.request.workspace_id"),
    source!("sandbox_metric_bindings", "owner", Sandboxes => "sandbox_id"),
    source!("resource_shares", "record.owner", Sandboxes => "sandbox_id", Agents => "record.selector.agent_id"),
    source!("resource_shares", "record.owner.subject", Sandboxes => "sandbox_id", Agents => "record.selector.agent_id"),
    source!("trigger_launch_input_protocols", "owner", Launches => "_id"),
    source!("agent_reuse_bindings", "owner", Sandboxes => "sandbox_id", Agents => "agent_id"),
    source!("provider_bindings", "record.owner", Bindings => "_id", Sandboxes => "record.sandbox_id",
        Workspaces => "record.workspace_id", Agents => "record.existing_agent.agent_id",
        Worktrees => "record.existing_agent.worktree_id", Sandboxes => "record.previous.sandbox_id",
        Workspaces => "record.previous.workspace_id"),
    source!("binding_conversations", "record.owner", Bindings => "record.binding_id", Sandboxes => "record.sandbox_id",
        Workspaces => "record.workspace_id", Agents => "record.agent_id", Worktrees => "record.worktree_id"),
    source!("provider_binding_preparations", "owner", Bindings => "binding_id",
        Sandboxes => "record.previous.sandbox_id", Workspaces => "record.previous.workspace_id",
        Agents => "record.previous.existing_agent.agent_id", Worktrees => "record.previous.existing_agent.worktree_id",
        Sandboxes => "record.reserved.sandbox_id", Workspaces => "record.reserved.workspace_id",
        Agents => "record.reserved.existing_agent.agent_id", Worktrees => "record.reserved.existing_agent.worktree_id"),
    source!("agents", "owner", Agents => "_id", Sandboxes => "sandbox_id", Workspaces => "workspace_id", Worktrees => "worktree_id"),
    source!("workspaces", "owner", Workspaces => "_id", Sandboxes => "sandbox_id"),
    source!("worktrees", "owner", Worktrees => "_id", Sandboxes => "sandbox_id", Workspaces => "workspace_id"),
    source!("trigger_launches", "owner", Launches => "_id", Sandboxes => "record.resolution.sandbox.id",
        Workspaces => "record.resolution.workspace.id", Agents => "record.resolution.agent.id"),
    source!("native_prepared_sandboxes", "record.ownership.owner", Sandboxes => "record.payload.id",
        Workspaces => "record.payload.workspaces.id", Agents => "record.payload.workspaces.agents.id",
        Worktrees => "record.payload.workspaces.agents.worktree_id"),
    source!("sandbox_usage_report_control", "record.owner_subject", Sandboxes => "record.sandbox_id"),
    source!("service_connection_handoffs", "owner", Launches => "launch_id"),
    source!("trigger_definitions", "owner", Triggers => "_id"),
    source!("cma_document_artifacts", "owner_subject", Documents => "_id"),
    source!("cma_document_artifacts", "audit_owner_subject", Documents => "_id"),
    source!("agent_profiles", "owner", AgentProfiles => "_id"),
    source!("workspace_profiles", "owner", WorkspaceProfiles => "_id"),
    source!("sandbox_profiles", "owner", SandboxProfiles => "_id"),
    source!("sandbox_usage_reports", "principal", Reports => "_id"),
];

pub(super) async fn discover(
    db: &Database,
    contexts: &mut [Context],
    usage_projections_present: bool,
) -> Result<(), Error> {
    let subjects: Vec<_> = contexts
        .iter()
        .map(|context| context.subject.clone())
        .collect();
    for source in SOURCES {
        let mut filter = doc! {source.owner:{"$in":&subjects}};
        match source.collection {
            "resource_policies" => {
                filter.insert("owner_kind", "person");
            }
            "resource_shares" if source.owner == "record.owner.subject" => {
                filter.insert("record.owner.kind", "person");
            }
            "agent_creation_provenance" => {
                filter.insert("record.owner.kind", "person");
            }
            "sandbox_usage_report_control" => {
                filter.insert("_id", doc! {"$regex":"^diagnostic:"});
            }
            _ => {}
        }
        scan(db, contexts, source, filter, &[source.owner], false).await?;
    }
    if usage_projections_present {
        discover_usage_projections(db, contexts).await?;
    }
    activity::protect_organizations(db, contexts).await?;
    // Actor attribution never grants personal ownership of organization data.
    let policy = source!("resource_policies", "owner_subject", Sandboxes => "_id");
    scan(
        db,
        contexts,
        &policy,
        doc! {"owner_kind":"organization",
        "record.organization_evidence.admitted_by.subject":{"$in":&subjects}},
        &["record.organization_evidence.admitted_by.subject"],
        true,
    )
    .await?;
    let provenance = source!("agent_creation_provenance", "record.owner.subject", Agents => "_id",
        Sandboxes => "record.sandbox_id", Workspaces => "record.workspace_id", Worktrees => "record.worktree_id");
    scan(
        db,
        contexts,
        &provenance,
        doc! {"record.owner.kind":"organization","$or":[
            {"record.created_by.subject":{"$in":&subjects}},
            {"record.creation_origin.launching_actor.subject":{"$in":&subjects}}
        ]},
        &[
            "record.created_by.subject",
            "record.creation_origin.launching_actor.subject",
        ],
        true,
    )
    .await?;
    // A retained organizational creation fact also protects a candidate derived
    // from an administrator's lifecycle operation after its parent is purged.
    if contexts
        .iter()
        .any(|context| !context.ids(Set::Sandboxes).is_empty())
    {
        scan(
            db,
            contexts,
            &provenance,
            doc! {"record.owner.kind":"organization", "record.sandbox_id":{"$in":contexts.iter().flat_map(|context|context.ids(Set::Sandboxes)).collect::<Vec<_>>() }},
            &[],
            true,
        )
        .await?;
    }
    Ok(())
}

pub(in crate::store::account_erasure) async fn discover_usage_projections(
    db: &Database,
    contexts: &mut [Context],
) -> Result<bool, Error> {
    let subjects: Vec<_> = contexts
        .iter()
        .map(|context| context.subject.clone())
        .collect();
    let report_count = |contexts: &[Context]| {
        contexts
            .iter()
            .map(|context| context.ids(Set::Reports).len())
            .sum::<usize>()
    };
    let before = report_count(contexts);
    let source = Source {
        collection: crate::store::migrations::usage_projections::COLLECTION,
        owner: "contributor",
        ids: &[(Set::Reports, "report_id")],
    };
    scan(
        db,
        contexts,
        &source,
        doc! {"kind":"contributor","contributor":{"$in":subjects}},
        &["contributor"],
        false,
    )
    .await?;
    Ok(report_count(contexts) != before)
}

// formal: core — Stream each bounded page through current parent protection before applying its checked historical row actions. | MongoDB and BSON | Forward the first read or row error and carry the source paths to each row and subject in their existing order. | store::account_erasure::ownership_rules::admit_history_row
async fn scan(
    db: &Database,
    contexts: &mut [Context],
    source: &Source,
    filter: Document,
    attribution: &[&str],
    protect: bool,
) -> Result<(), Error> {
    let collection =
        crate::store::durability::majority_collection::<Document>(db, source.collection);
    let mut projection = doc! {"_id":1};
    for (_, path) in source.ids {
        projection.insert(*path, 1);
    }
    for path in attribution {
        projection.insert(*path, 1);
    }
    // Each durable source streams once for the whole cohort and is then
    // cached. A projected page validates parent authority before capacity is
    // charged, so an administrator's organization children never become data
    // owned by that person's deletion.
    let mut cursor = collection
        .find(filter)
        .projection(projection)
        .batch_size(PAGE as u32)
        .await?;
    let read = history_root_read(source.ids, attribution);
    loop {
        let mut rows = Vec::new();
        while rows.len() < PAGE as usize {
            let Some(row) = cursor.try_next().await? else {
                break;
            };
            rows.push(row);
        }
        protect_parents(db, contexts, &read, &rows).await?;
        for row in &rows {
            for context in contexts.iter_mut() {
                apply_history_row(context, source, &read, row, protect)?;
            }
        }
        if rows.len() < PAGE as usize {
            break;
        }
    }
    Ok(())
}
// formal: core — Admit only an attributed row whose current Sandbox roots are unprotected, then apply the checked effect to each projected field. | BSON and inventory sets | Forward the first failed field or inventory write before processing the next field. | store::account_erasure::ownership_rules::admit_history_row
fn apply_history_row(
    context: &mut Context,
    source: &Source,
    read: &HistoryRootRead<'_>,
    row: &Document,
    protect: bool,
) -> Result<(), Error> {
    let attribution = observe_history_match(context, row, &read.attribution);
    let protected: Vec<_> = read
        .roots
        .iter()
        .flat_map(|path| strings(row, path))
        .map(|id| context.protected.contains(id))
        .collect();
    if !admit_history_row(attribution, &protected) {
        return Ok(());
    }
    let scalar_id = row.get_str("_id").is_ok();
    for &(set, path) in source.ids {
        match history_field_action(set, path, scalar_id, protect) {
            HistoryFieldAction::InvalidIdentity => {
                return Err(Error::InvalidRecord(source.collection).attribute(&context.subject));
            }
            HistoryFieldAction::AddInventory(set) => {
                for id in strings(row, path) {
                    context.add(set, id)?;
                }
            }
            HistoryFieldAction::ProtectSandbox => {
                for id in strings(row, path) {
                    context.protect(Set::Sandboxes, id);
                }
            }
            HistoryFieldAction::Ignore => {}
        }
    }
    context.bounds()
}

// formal: core — Use the checked historical page query set at both stores and the checked interest set for each subject. | MongoDB and BSON | Preserve the projected root identities and their subject order through both reads. | store::account_erasure::ownership_rules::history_page_roots
async fn protect_parents(
    db: &Database,
    contexts: &mut [Context],
    read: &HistoryRootRead<'_>,
    rows: &[Document],
) -> Result<(), Error> {
    let protection = historical_page_protection(contexts, read, rows);
    let mut ids: Vec<_> = protection.query.into_iter().collect();
    if ids.is_empty() {
        return Ok(());
    }
    ids.sort_unstable();
    let [(policy_collection, policy_owner), (sandbox_collection, sandbox_owner)] =
        inventory_root_reads();
    let policies: Vec<_> =
        crate::store::durability::majority_collection::<Document>(db, policy_collection)
            .find(doc! {"_id":{"$in":&ids}})
            .projection(doc! {"owner_kind":1,(policy_owner):1})
            .await?
            .try_collect()
            .await?;
    let roots: Vec<_> =
        crate::store::durability::majority_collection::<Document>(db, sandbox_collection)
            .find(doc! {"_id":{"$in":&ids}})
            .projection(doc! {(sandbox_owner):1})
            .await?
            .try_collect()
            .await?;
    for (context, interested) in contexts.iter_mut().zip(protection.interested) {
        for row in policies.iter().chain(&roots) {
            let Ok(id) = row.get_str("_id") else {
                continue;
            };
            match history_parent_protection(
                &context.subject,
                interested.contains(id),
                row.get_str("owner_kind").ok(),
                row.get_str(policy_owner).ok(),
                row.get_str(sandbox_owner).ok(),
            ) {
                RootProtection::Organization => {
                    context.protect(Set::Sandboxes, id);
                    context.organization_sandboxes.insert(id.into());
                }
                RootProtection::Foreign => context.protect(Set::Sandboxes, id),
                RootProtection::Unprotected => {}
            }
        }
        context.exclude_protected();
    }
    Ok(())
}

// formal: core — Project one evidence row per MongoDB result and one attribution per subject. | BSON | Forward every observed root and preserve the original page and subject order. | store::account_erasure::ownership_rules::history_page_roots
fn historical_page_protection(
    contexts: &[Context],
    read: &HistoryRootRead<'_>,
    rows: &[Document],
) -> HistoryPageRoots {
    let page: Vec<_> = rows
        .iter()
        .map(|row| HistoryPageRow {
            roots: read.roots.iter().flat_map(|path| strings(row, path)).collect(),
            attributions: contexts
                .iter()
                .map(|context| observe_history_match(context, row, &read.attribution))
                .collect(),
        })
        .collect();
    history_page_roots(&page, contexts.len())
}

// formal: core — Bind the source's attribution plan to the observed subject strings or memberships in the current Sandbox inventory. | BSON and inventory sets | Forward every observed attribution to the matching rule. | store::account_erasure::ownership_rules::match_history_row
fn observe_history_match(
    context: &Context,
    row: &Document,
    attribution: &HistoryAttributionRead<'_>,
) -> HistoryMatch {
    match attribution {
        HistoryAttributionRead::CachedParent(path) => {
            let cached = context.sets.get(&Set::Sandboxes);
            let memberships: Vec<_> = strings(row, path)
                .into_iter()
                .map(|id| cached.is_some_and(|ids| ids.contains(id)))
                .collect();
            match_history_row(HistoryAttribution::CachedParents(&memberships))
        }
        HistoryAttributionRead::SubjectPaths(paths) => {
            let observed: Vec<_> = paths.iter().flat_map(|path| strings(row, path)).collect();
            match_history_row(HistoryAttribution::Subject {
                subject: &context.subject,
                observed: &observed,
            })
        }
    }
}

#[cfg(test)]
#[test]
fn historical_roots_keep_all_matching_rows() {
    let subject_paths = ["record.actor", "record.delegate"];
    let fields = [
        (Set::Sandboxes, "record.sandbox_id"),
        (Set::Agents, "record.agent_id"),
        (Set::Sandboxes, "record.previous.sandbox_id"),
    ];
    let rows = [
        doc! {"record":{"sandbox_id":"first","agent_id":"unrelated-agent","actor":"member"}},
        doc! {"record":{"sandbox_id":"foreign","actor":"another"}},
        doc! {"record":{
            "sandbox_id":["stale","cached"],"agent_id":"another-agent",
            "previous":{"sandbox_id":"tail"},"delegate":["another","member"],
        }},
    ];
    let mut context = Context {
        subject: "member".to_owned(),
        ..Context::default()
    };
    context
        .sets
        .entry(Set::Sandboxes)
        .or_default()
        .insert("cached".to_owned());
    let attributed = history_root_read(&fields, &subject_paths);
    let cached = history_root_read(&fields, &[]);
    assert_eq!(
        historical_page_protection(std::slice::from_ref(&context), &attributed, &rows).interested,
        vec![std::collections::HashSet::from(["first", "stale", "cached", "tail"].map(str::to_owned))],
    );
    assert_eq!(
        historical_page_protection(&[context], &cached, &rows).interested,
        vec![std::collections::HashSet::from(["stale", "cached", "tail"].map(str::to_owned))],
    );
}

#[cfg(test)]
#[test]
fn historical_protection_uses_both_page_ends_and_keeps_a_shared_root() {
    let mut rows = [
        doc! {"actor":"other","sandbox_id":"unrelated","previous":"shared"},
        doc! {"actor":"member","sandbox_id":"organization","previous":"shared"},
    ];
    let contexts = [
        Context { subject: "member".into(), ..Context::default() },
        Context { subject: "other".into(), ..Context::default() },
    ];
    let fields = [(Set::Sandboxes, "sandbox_id"), (Set::Sandboxes, "previous")];
    let read = history_root_read(&fields, &["actor"]);
    for _ in 0..2 {
        let observed = historical_page_protection(&contexts, &read, &rows);
        assert_eq!(observed.query, std::collections::HashSet::from(["unrelated", "organization", "shared"].map(str::to_owned)));
        assert_eq!(observed.interested, vec![
            std::collections::HashSet::from(["organization", "shared"].map(str::to_owned)),
            std::collections::HashSet::from(["unrelated", "shared"].map(str::to_owned)),
        ]);
        rows.reverse();
    }
}

#[cfg(test)]
#[test]
fn historical_scan_checks_subject_and_every_protected_root() {
    let source = source!("history", "actor", Agents => "_id",
        Sandboxes => "record.sandbox_id", Sandboxes => "record.previous");
    let paths = [source.owner];
    let read = history_root_read(source.ids, &paths);
    let mut context = Context {
        subject: "member".to_owned(),
        ..Context::default()
    };
    context.protect(Set::Sandboxes, "held");

    let unrelated = doc! {"_id":7,"actor":"another"};
    apply_history_row(&mut context, &source, &read, &unrelated, false).unwrap();
    let held = doc! {"_id":7, "actor":["another","member"],
    "record":{"sandbox_id":"clear","previous":"held"}};
    apply_history_row(&mut context, &source, &read, &held, false).unwrap();
    assert!(context.sets.is_empty());

    let admitted = doc! {"_id":"agent","actor":["another","member"],
    "record":{"sandbox_id":"clear","previous":"second"}};
    apply_history_row(&mut context, &source, &read, &admitted, false).unwrap();
    assert_eq!(context.ids(Set::Agents), ["agent"]);
    assert_eq!(context.ids(Set::Sandboxes), ["clear", "second"]);
}

#[cfg(test)]
#[test]
fn historical_scan_keeps_field_order_and_protects_only_sandboxes() {
    let source = source!("history", "actor", Sandboxes => "first", Agents => "_id",
        Worktrees => "record.worktree", Sandboxes => "second");
    let paths = [source.owner];
    let read = history_root_read(source.ids, &paths);
    let mut context = Context {
        subject: "member".to_owned(),
        ..Context::default()
    };

    let malformed = doc! {"_id":7,"actor":"member","first":"prefix","second":"skipped"};
    assert!(apply_history_row(&mut context, &source, &read, &malformed, true).is_err());
    assert_eq!(context.protected, BTreeSet::from(["prefix".to_owned()]));

    let organization = doc! {"_id":"agent","actor":"member","first":"root-1","second":"root-2",
    "record":{"worktree":"worktree"}};
    apply_history_row(&mut context, &source, &read, &organization, true).unwrap();
    assert!(context.sets.is_empty());
    assert_eq!(
        context.protected,
        BTreeSet::from(["prefix", "root-1", "root-2"].map(str::to_owned)),
    );
}

pub(super) fn indexes() -> Vec<(&'static str, &'static str)> {
    SOURCES
        .iter()
        .map(|source| (source.collection, source.owner))
        .collect()
}
