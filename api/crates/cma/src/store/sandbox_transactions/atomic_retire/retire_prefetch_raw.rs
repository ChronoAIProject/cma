//! Raw-BSON prefetch decoding and projection stages for sandbox retirement.

use std::collections::HashMap;

use mongodb::bson::{doc, Bson, Document, RawDocument, RawDocumentBuf};

use super::corrupt;
use crate::store::sandbox_transactions::ApplyError;

/// Strip creation and warm-pool fields unused by retirement. The full profile
/// snapshot is needed to verify the original admission fingerprint.
/// Preserves `warm_pool_v2_detached_authority`, `op_create_allocation_dispatch`,
/// and all pause/revive/image-update receipt sidecars read by retirement proofs.
pub(super) fn sandbox_projection_stage() -> Document {
    doc! { "$set": {
        "warm_pool_v2_claim_guard": "$$REMOVE",
        "op_create_workspace": "$$REMOVE",
        "op_create_workspace_lineage": "$$REMOVE",
        "op_create_additional_workspaces": "$$REMOVE",
        "op_create_provider_posts": "$$REMOVE",
        "op_create_publication_session": "$$REMOVE",
        "op_create_publication_at": "$$REMOVE",
        "op_image_update_rollback": "$$REMOVE",
        "op_image_update_target_dispatch": "$$REMOVE",
    } }
}

/// Single-document `$lookup` on `account_deletions` matching
/// `account_deletions::subject_erasing_filter(owner)` in the same snapshot tx.
pub(super) fn account_deletions_lookup(owner: &layer2_core::SubjectId) -> Document {
    doc! { "$lookup": {
        "from": crate::store::account_deletions::RECORDS,
        "pipeline": [
            { "$match": {
                "subject_hash": layer2_core::account_deletion::subject_hash(owner),
                "$or": [
                    { "active_subject_hash": { "$exists": true } },
                    { "status": { "$ne": "completed" } },
                    { "status": { "$type": "array" } },
                ],
            } },
            { "$project": { "_id": 1 } },
            { "$limit": 1_i64 },
        ],
        "as": "account_deletions",
    } }
}

/// Nested `$lookup` inside the `agents` subpipeline fetching at most two
/// untouched raw `agent_log` tail documents via `{ agent_id: 1, seq: 1 }`:
/// - Segmented or integrity-less agents seek past `MaxKey` (0 docs read).
/// - `head_seq == 0` seeks from `MinKey` (catches any entry, including negative `seq`).
/// - `head_seq > 0` seeks from `head_seq` (tight index bound, 1 doc when healthy).
pub(super) fn legacy_log_tail_lookup(agent_log_collection: &str) -> Document {
    let head_seq = "$agent_log_integrity_v1.head_seq";
    doc! { "$lookup": {
        "from": agent_log_collection,
        "localField": "_id",
        "foreignField": "agent_id",
        "let": {
            "min_seq": {
                "$cond": [
                    { "$or": [
                        { "$ne": [{ "$type": "$agent_log_format_v1" }, "missing"] },
                        { "$not": [{ "$in": [{ "$type": head_seq }, ["int", "long"]] }] },
                        { "$lt": [head_seq, 0_i64] },
                    ] },
                    { "$literal": Bson::MaxKey },
                    { "$cond": [
                        { "$gt": [head_seq, 0_i64] },
                        head_seq,
                        { "$literal": Bson::MinKey },
                    ] },
                ]
            },
        },
        "pipeline": [
            { "$match": { "$expr": { "$gte": ["$seq", "$$min_seq"] } } },
            { "$sort": { "seq": 1 } },
            { "$limit": 2_i64 },
        ],
        "as": "legacy_log_tail",
    } }
}

/// Build the union of `model_budget_reservations` `_id` keys needed for busy
/// sandboxes (unfinished commands and agents with an active turn). Evaluates to
/// `[]` on idle sandboxes so the following `$lookup` does zero index work.
pub(super) fn budget_keys_expr() -> Document {
    doc! {
        "$concatArrays": [
            { "$map": {
                "input": { "$filter": {
                    "input": "$unfinished_commands",
                    "as": "cmd",
                    "cond": { "$eq": [{ "$type": "$$cmd._id" }, "string"] },
                } },
                "as": "cmd",
                "in": { "$concat": ["command:", "$$cmd._id"] },
            } },
            { "$map": {
                "input": { "$filter": {
                    "input": "$agents",
                    "as": "ag",
                    "cond": { "$and": [
                        { "$eq": [{ "$type": "$$ag._id" }, "string"] },
                        { "$in": [
                            { "$type": "$$ag.record.conversation.active_turn" },
                            ["int", "long"],
                        ] },
                    ] },
                } },
                "as": "ag",
                "in": { "$concat": [
                    "turn:",
                    "$$ag._id",
                    ":",
                    { "$toString": "$$ag.record.conversation.active_turn" },
                ] },
            } },
        ]
    }
}

/// Decode the raw aggregation result into `(batch_doc, agents, legacy_log_tails)`
/// without round-tripping `legacy_log_tail` elements through `Document`, so
/// raw BSON bytes match `hash_raw(raw.as_bytes())` byte-for-byte.
pub(super) fn decode_raw_batch(
    raw_batch: &RawDocument,
) -> Result<
    (
        Document,
        Vec<Document>,
        HashMap<String, Vec<RawDocumentBuf>>,
    ),
    ApplyError,
> {
    let mut batch = Document::new();
    let mut agents = None;
    let mut tails = HashMap::new();
    for item in raw_batch.iter() {
        let (key, value) = item.map_err(corrupt)?;
        if key.as_str() == "agents" {
            let raw_agents = value
                .as_array()
                .ok_or_else(|| corrupt("invalid retirement prefetch agents"))?;
            let mut decoded_agents = Vec::new();
            for agent_item in raw_agents {
                let raw_agent = agent_item
                    .map_err(corrupt)?
                    .as_document()
                    .ok_or_else(|| corrupt("invalid retirement prefetch agent"))?;
                let mut agent_doc = Document::new();
                let mut agent_tails = None;
                for field in raw_agent.iter() {
                    let (field_key, field_value) = field.map_err(corrupt)?;
                    if field_key.as_str() == "legacy_log_tail" {
                        let raw_tails = field_value.as_array().ok_or_else(|| {
                            corrupt("invalid retirement prefetch legacy_log_tail")
                        })?;
                        let mut entries = Vec::new();
                        for tail_item in raw_tails {
                            let raw_log =
                                tail_item.map_err(corrupt)?.as_document().ok_or_else(|| {
                                    corrupt("invalid retirement prefetch legacy_log_tail entry")
                                })?;
                            entries.push(raw_log.to_owned());
                        }
                        agent_tails = Some(entries);
                    } else {
                        agent_doc.insert(
                            field_key.as_str(),
                            Bson::try_from(field_value).map_err(corrupt)?,
                        );
                    }
                }
                let agent_id = agent_doc
                    .get_str("_id")
                    .map_err(|_| corrupt("missing retirement prefetch agent _id"))?
                    .to_owned();
                let entries = agent_tails
                    .ok_or_else(|| corrupt("missing retirement prefetch legacy_log_tail"))?;
                tails.insert(agent_id, entries);
                decoded_agents.push(agent_doc);
            }
            agents = Some(decoded_agents);
        } else {
            batch.insert(key.as_str(), Bson::try_from(value).map_err(corrupt)?);
        }
    }
    let agents = agents.ok_or_else(|| corrupt("missing retirement prefetch agents"))?;
    Ok((batch, agents, tails))
}

#[cfg(test)]
mod tests {
    use super::super::{build_retiring_sandbox, Parent};
    use super::sandbox_projection_stage;
    use crate::sandbox::native_retire::{
        classify_retirement_admission, RetireAdmission, RetireRequest,
    };
    use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
    use crate::store::sandboxes::admitted_sandbox_document;
    use layer2_core::profiles::{content_digest, EnvironmentVariable};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName};
    use layer2_core::sandbox::{
        RuntimeBinding, SandboxOrigin, SandboxRuntimeImageOrigin, SandboxStatus,
    };
    use mongodb::bson::{self, Document};

    // Apply the retirement pipeline's $$REMOVE paths to the stored BSON row.
    fn remove_field(row: &mut Document, path: &str) {
        if let Some((field, rest)) = path.split_once('.') {
            if let Ok(child) = row.get_document_mut(field) {
                remove_field(child, rest);
            }
        } else {
            row.remove(path);
        }
    }

    #[test]
    fn retires_active_machine_with_its_original_admission_profile() {
        let mut fresh = crate::store::sandbox_admission_mongo_integration_tests::sandbox(
            "sbx_machine",
            "create-machine",
        );
        fresh.origin = SandboxOrigin::Lifecycle {
            operation_id: "create-machine".into(),
        };
        let home = native_home(&fresh.id);
        let image = home
            .native_pool
            .as_ref()
            .unwrap()
            .request
            .pool
            .spec
            .image
            .uri
            .clone();
        let content = &mut fresh.profile.content;
        content.runtime_image = Some(image.clone());
        content.environment_variables.push(EnvironmentVariable {
            name: "CMA_MACHINE_INCLUDED".into(),
            value: "1".into(),
        });
        content.software_install_commands.push("true".into());
        fresh.profile.digest = content_digest(content).unwrap();
        let now = fresh.created_at.clone();
        let now_ms = bson::DateTime::parse_rfc3339_str(&now)
            .unwrap()
            .timestamp_millis();
        let name = SandboxAdmissionName::Exact(fresh.name.clone());
        let admission = SandboxAdmission::new(fresh, name, 4, now.clone()).unwrap();
        let mut active = admission.sandbox;
        active
            .transition(SandboxStatus::Active, now.clone(), None)
            .unwrap();
        active.lifecycle.runtime_image_origin = Some(SandboxRuntimeImageOrigin::ManagedMachine);
        active.lifecycle.runtime_generation_high_water = 1;
        active.lifecycle.home = Some(Box::new(home));
        active.runtime = Some(RuntimeBinding {
            boot_id: Some("b".repeat(32)),
            runtime_id: "machine-runtime".into(),
            runtime_version: image,
            provision_generation: Some(1),
            bound_at: now.clone(),
        });
        let create = ActiveOpLease::successor(
            None,
            "create-machine".into(),
            MajorOpKind::ClaimPreparedSandbox,
            "worker".into(),
            now_ms,
        )
        .unwrap();
        let mut row = admitted_sandbox_document(
            &active,
            2,
            &admission.name,
            &admission.admission_fingerprint,
        )
        .unwrap();
        row.insert("op_lease", bson::serialize_to_document(&create).unwrap());
        assert_eq!(row.get_i64("document_schema_version").unwrap(), 7);

        for (path, expression) in sandbox_projection_stage().get_document("$set").unwrap() {
            assert_eq!(expression.as_str(), Some("$$REMOVE"));
            remove_field(&mut row, path);
        }
        let parent = Parent::from_row(row).unwrap();
        let request = RetireRequest {
            sandbox_id: &active.id,
            owner: &active.owner,
            op_id: "retire-machine",
            member: "worker",
            now_ms,
        };
        let RetireAdmission::Seal(lease) =
            classify_retirement_admission(&request, parent.status, parent.lease.as_ref()).unwrap()
        else {
            panic!("an active Machine must admit a new retirement");
        };
        let retiring = build_retiring_sandbox(parent.aggregate, lease, &now).unwrap();
        assert_eq!(retiring.status, SandboxStatus::Retiring);
        assert_eq!(retiring.revision, active.revision + 1);
        assert_eq!(retiring.profile, active.profile);
        assert_eq!(
            retiring.in_flight_operation().unwrap().op_kind,
            MajorOpKind::RetireSandbox
        );
    }
}
