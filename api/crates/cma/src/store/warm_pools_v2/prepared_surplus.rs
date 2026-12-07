//! Four-record fenced generation-mismatch and surplus retirement for `MongoPreparedBufferPort`.

use futures_util::TryStreamExt as _;
use layer2_core::{now_rfc3339, released_runtime::ReleasedLane, warm_pool::WarmPoolLane};
use layer3_adapter::ReleasedRuntime;
use mongodb::bson::{doc, Bson, DateTime, Document};

use super::documents::signed_u64;
use super::prepared_buffer::{lane_channel, target_document_id, MongoPreparedBufferPort};
use super::WarmPoolV2StoreError;
use crate::sandbox::native_prepared::worker_v2::PreparedPoolIdentity;

pub(super) const POOL_ID_FIELD: &str =
    "record.payload.home.receipt.native_authority.claim.request.pool.config_sha256";
pub(super) const TEMPLATE_NAME_FIELD: &str =
    "record.payload.home.receipt.native_authority.claim.request.pool.template_name";
pub(super) const POOL_UID_FIELD: &str =
    "record.payload.home.receipt.native_authority.claim.request.pool.uid";
pub(super) const TEMPLATE_UID_FIELD: &str =
    "record.payload.home.receipt.native_authority.claim.request.pool.template_uid";

// Matches `store/native_prepared/work.rs`: canonical UTC RFC3339 format so
// Mongo `$convert` and lexicographic bounds agree with server `$$NOW`.
const CANONICAL_TIME: &str = r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$";
const MAX_SURPLUS_CAS_RETRIES: usize = 8;

/// Extracted provider pool and template identities from a prepared reservation row.
#[derive(Debug, Default)]
pub(super) struct SlotIdentity {
    pub pool_id: Option<String>,
    pub template_name: Option<String>,
    pub pool_uid: Option<String>,
    pub template_uid: Option<String>,
}

pub(super) fn extract_slot_identity(doc: &Document) -> SlotIdentity {
    let Some(pool) = doc
        .get_document("record")
        .ok()
        .and_then(|record| record.get_document("payload").ok())
        .and_then(|payload| payload.get_document("home").ok())
        .and_then(|home| home.get_document("receipt").ok())
        .and_then(|receipt| receipt.get_document("native_authority").ok())
        .and_then(|auth| auth.get_document("claim").ok())
        .and_then(|claim| claim.get_document("request").ok())
        .and_then(|req| req.get_document("pool").ok())
    else {
        return SlotIdentity::default();
    };
    let non_empty = |k: &str| {
        pool.get_str(k)
            .ok()
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    SlotIdentity {
        pool_id: non_empty("config_sha256"),
        template_name: non_empty("template_name"),
        pool_uid: non_empty("uid"),
        template_uid: non_empty("template_uid"),
    }
}

/// Read the authoritative pool/template binding UIDs from `warm_pool_targets_v2`
/// when the reflector cache has not observed `active_pool_id`.
pub(super) async fn resolve_pool_identity_from_store(
    port: &MongoPreparedBufferPort,
    lane: WarmPoolLane,
    active_image: &str,
    release_seq: u64,
    active_pool_id: &str,
) -> Result<Option<PreparedPoolIdentity>, String> {
    let Some(target_doc) = port
        .pools()
        .targets
        .find_one(doc! {
            "_id": active_pool_id,
            "lane_machine": lane.is_machine(),
            "image": active_image,
            "status": { "$ne": "retired" },
        })
        .await
        .map_err(|error| error.to_string())?
    else {
        return Ok(None);
    };
    let binding = target_doc.get_document("binding").ok();
    let non_empty = |k: &str| {
        binding
            .and_then(|b| b.get_str(k).ok())
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    Ok(Some(PreparedPoolIdentity {
        release_seq,
        pool_id: Some(active_pool_id.to_owned()),
        template_name: non_empty("template_name"),
        pool_uid: non_empty("uid"),
        template_uid: non_empty("template_uid"),
    }))
}

fn opt_bson(value: Option<&str>) -> Bson {
    value.map(Bson::from).unwrap_or(Bson::Null)
}

/// Conditionally write `lane_releases` inside the active snapshot transaction so
/// a concurrent promotion or release-seq change cannot commit undetected.
pub(super) async fn fence_lane_release_in_session(
    port: &MongoPreparedBufferPort,
    lane: WarmPoolLane,
    active_image: &str,
    identity: &PreparedPoolIdentity,
    session: &mut mongodb::ClientSession,
) -> Result<(), WarmPoolV2StoreError> {
    let release_seq = signed_u64(identity.release_seq, "release_seq")?;
    let filter = doc! {
        "_id": lane.as_str(),
        "status": "active",
        "release_seq": release_seq,
        "active_image": active_image,
        "active_default_pool_id": opt_bson(identity.pool_id.as_deref()),
    };
    let res = port
        .pools()
        .lane_releases
        .update_one(filter, doc! { "$inc": { "prepared_fence": 1_i64 } })
        .session(&mut *session)
        .await?;
    if res.matched_count != 1 {
        return Err(WarmPoolV2StoreError::Conflict("prepared_release_changed"));
    }
    Ok(())
}

/// Conditionally write all four authority records inside one snapshot transaction:
/// `released_runtimes`, `lane_releases`, `warm_pool_targets_v2`, and the prepared
/// target document in `native_prepared_sandboxes`.
async fn fence_four_records_in_session(
    port: &MongoPreparedBufferPort,
    lane: WarmPoolLane,
    active_image: &str,
    release: &ReleasedRuntime,
    released_lane: ReleasedLane,
    identity: &PreparedPoolIdentity,
    target_i32: i32,
    session: &mut mongodb::ClientSession,
) -> Result<(), WarmPoolV2StoreError> {
    port.reservations()
        .fence_released_admission(release, released_lane, &mut *session)
        .await
        .map_err(|_| WarmPoolV2StoreError::Conflict("prepared_release_changed"))?;
    fence_lane_release_in_session(port, lane, active_image, identity, &mut *session).await?;
    if let Some(pid) = identity.pool_id.as_deref() {
        let pool_filter = doc! {
            "_id": pid,
            "status": { "$ne": "retired" },
            "binding.template_name": opt_bson(identity.template_name.as_deref()),
            "binding.uid": opt_bson(identity.pool_uid.as_deref()),
            "binding.template_uid": opt_bson(identity.template_uid.as_deref()),
        };
        let pool_res = port
            .pools()
            .targets
            .update_one(pool_filter, doc! { "$inc": { "prepared_fence": 1_i64 } })
            .session(&mut *session)
            .await?;
        if pool_res.matched_count != 1 {
            return Err(WarmPoolV2StoreError::Conflict(
                "prepared_pool_binding_changed",
            ));
        }
    }
    let fenced_target = port
        .native_prepared()
        .find_one_and_update(
            doc! {
                "_id": target_document_id(lane),
                "kind": "target",
                "target": target_i32,
            },
            doc! { "$inc": { "fence": 1_i64 } },
        )
        .session(&mut *session)
        .await?;
    if fenced_target.is_none() {
        return Err(WarmPoolV2StoreError::Conflict("prepared_target_changed"));
    }
    Ok(())
}

fn identity_fields(identity: &PreparedPoolIdentity) -> [(&'static str, Option<&str>); 4] {
    [
        (POOL_ID_FIELD, identity.pool_id.as_deref()),
        (TEMPLATE_NAME_FIELD, identity.template_name.as_deref()),
        (POOL_UID_FIELD, identity.pool_uid.as_deref()),
        (TEMPLATE_UID_FIELD, identity.template_uid.as_deref()),
    ]
}

fn same_image_mismatch_clause(identity: &PreparedPoolIdentity) -> Option<Document> {
    let clauses: Vec<Document> = identity_fields(identity)
        .into_iter()
        .filter_map(|(field, value)| value.map(|v| doc! { field: { "$ne": v } }))
        .collect();
    (!clauses.is_empty()).then(|| doc! { "$or": clauses })
}

fn matching_fields(active_image: &str, identity: &PreparedPoolIdentity, filter: &mut Document) {
    filter.insert("record.plan.warm.runtime_version", active_image);
    for (field, value) in identity_fields(identity) {
        if let Some(value) = value {
            filter.insert(field, value);
        }
    }
}

fn server_due(field: &str) -> Document {
    let parsed = doc! {
        "$convert": {
            "input": format!("${field}"),
            "to": "date",
            "onError": Bson::Null,
            "onNull": Bson::Null,
        }
    };
    doc! {
        "$and": [
            { "$ne": [parsed.clone(), Bson::Null] },
            { "$lte": [parsed, "$$NOW"] },
        ]
    }
}

struct ReadyCandidate {
    id: String,
    revision: i64,
    lease_token: Bson,
    home: Option<layer2_core::sandbox::SandboxHome>,
}

fn eligible_ready_candidate(row: &Document, at: &str) -> Option<ReadyCandidate> {
    if row.get_str("state").ok() != Some("ready") {
        return None;
    }
    let record = row.get_document("record").ok()?;
    if !matches!(record.get("ownership"), None | Some(Bson::Null)) {
        return None;
    }
    let payload = record.get_document("payload").ok()?;
    if payload.get_str("state").ok() != Some("ready") {
        return None;
    }
    let revision = row.get_i64("revision").ok()?;
    if payload.get_i64("revision").ok() != Some(revision) {
        return None;
    }
    let lease_until = row.get_str("lease_until").ok()?;
    if layer2_core::seconds_from_rfc3339(lease_until).is_none() || lease_until > at {
        return None;
    }
    Some(ReadyCandidate {
        id: row.get_str("_id").ok()?.to_owned(),
        revision,
        lease_token: row.get("lease_token").cloned().unwrap_or(Bson::Null),
        home: crate::store::outbox_debts::prepared_home_from_doc(row),
    })
}

async fn mark_candidate_retiring_cas(
    port: &MongoPreparedBufferPort,
    lane: WarmPoolLane,
    candidate: &ReadyCandidate,
    extra_filter: &Document,
    reason: &str,
    at: &str,
    now_ms: i64,
    session: &mut mongodb::ClientSession,
) -> Result<(), WarmPoolV2StoreError> {
    let mut cas_filter = doc! {
        "_id": &candidate.id,
        "kind": "reservation",
        "machine": lane_channel(lane),
        "record.payload.home.receipt.native_authority": { "$type": "object" },
        "state": "ready",
        "record.payload.state": "ready",
        "revision": candidate.revision,
        "record.payload.revision": candidate.revision,
        "record.ownership": Bson::Null,
        "lease_token": candidate.lease_token.clone(),
        "lease_until": { "$lte": at, "$regex": CANONICAL_TIME },
        "$expr": server_due("lease_until"),
    };
    cas_filter.extend(extra_filter.clone());
    let update = doc! {
        "$inc": { "revision": 1_i64, "record.payload.revision": 1_i64 },
        "$set": {
            "state": "retiring",
            "record.payload.state": "retiring",
            "retire_reason": reason,
            "updated_at_ms": now_ms,
            "check_after": at,
        },
        "$unset": { "workspace_completion_v1": "" },
    };
    let result = port
        .native_prepared()
        .update_one(cas_filter, update)
        .session(&mut *session)
        .await?;
    if result.matched_count != 1 {
        return Err(WarmPoolV2StoreError::Conflict("surplus_cas_lost"));
    }
    if let Some(home) = candidate.home.as_ref() {
        let sandbox_id = layer2_core::SandboxId(candidate.id.clone());
        port.pools()
            .outbox
            .upsert_prepared_home_release(session, &sandbox_id, home, now_ms)
            .await?;
    }
    Ok(())
}

async fn retire_with_fenced_recount<F>(
    port: &MongoPreparedBufferPort,
    lane: WarmPoolLane,
    active_image: &str,
    identity: &PreparedPoolIdentity,
    desired: usize,
    base_query: Document,
    extra_filter: Document,
    reason: &'static str,
    select: F,
) -> Result<usize, String>
where
    F: Fn(&mut Vec<Document>, &str) -> Vec<ReadyCandidate> + Sync,
{
    let target_i32 = i32::try_from(desired).map_err(|error| error.to_string())?;
    let (release, released_lane) = port.current_release(lane, active_image)?;

    for attempt in 0..MAX_SURPLUS_CAS_RETRIES {
        let at = now_rfc3339();
        let now_ms = DateTime::now().timestamp_millis();
        let outcome = port
            .pools()
            .run_snapshot_tx(|session, _| {
                let release = &release;
                let base_query = &base_query;
                let extra_filter = &extra_filter;
                let at = &at;
                let select = &select;
                Box::pin(async move {
                    fence_four_records_in_session(
                        port,
                        lane,
                        active_image,
                        release,
                        released_lane,
                        identity,
                        target_i32,
                        &mut *session,
                    )
                    .await?;
                    let mut cursor = port
                        .native_prepared()
                        .find(base_query.clone())
                        .session(&mut *session)
                        .await?;
                    let mut rows: Vec<Document> =
                        cursor.stream(&mut *session).try_collect().await?;
                    let candidates = select(&mut rows, at);
                    let mut retired = 0_usize;
                    for candidate in &candidates {
                        mark_candidate_retiring_cas(
                            port,
                            lane,
                            candidate,
                            extra_filter,
                            reason,
                            at,
                            now_ms,
                            &mut *session,
                        )
                        .await?;
                        retired += 1;
                    }
                    Ok(retired)
                })
            })
            .await;

        match outcome {
            Ok(retired) => return Ok(retired),
            Err(WarmPoolV2StoreError::Conflict("surplus_cas_lost"))
                if attempt + 1 < MAX_SURPLUS_CAS_RETRIES =>
            {
                continue;
            }
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("prepared retirement CAS retries exhausted".into())
}

/// Retire same-image slots whose pool/template name or UID no longer matches
/// the lane's active binding. Only unowned `Ready` slots with expired leases
/// transition; held/in-flight slots are deferred and lost CAS retries recount.
pub(super) async fn retire_generation_mismatched_slots(
    port: &MongoPreparedBufferPort,
    lane: WarmPoolLane,
    active_image: &str,
    identity: &PreparedPoolIdentity,
    desired: usize,
) -> Result<usize, String> {
    let Some(mismatch) = same_image_mismatch_clause(identity) else {
        return Ok(0);
    };
    let mut extra = doc! { "record.plan.warm.runtime_version": active_image };
    extra.extend(mismatch);
    let mut query = doc! {
        "kind": "reservation",
        "machine": lane_channel(lane),
        "record.payload.home.receipt.native_authority": { "$type": "object" },
        "state": "ready",
        "record.ownership": Bson::Null,
    };
    query.extend(extra.clone());
    retire_with_fenced_recount(
        port,
        lane,
        active_image,
        identity,
        desired,
        query,
        extra,
        "lane_generation_changed",
        |rows, at| {
            rows.sort_by(|l, r| {
                r.get_str("_id")
                    .unwrap_or_default()
                    .cmp(l.get_str("_id").unwrap_or_default())
            });
            rows.iter()
                .filter_map(|row| eligible_ready_candidate(row, at))
                .collect()
        },
    )
    .await
}

/// Atomically fence all four authority records, recount matching unowned live
/// stock, retain the lowest `_id`s, and mark eligible `Ready` excess from the
/// highest `_id`s as `Retiring` with expired-lease and revision CAS guards.
pub(super) async fn retire_surplus_slots(
    port: &MongoPreparedBufferPort,
    lane: WarmPoolLane,
    active_image: &str,
    identity: &PreparedPoolIdentity,
    desired: usize,
) -> Result<usize, String> {
    let mut match_doc = Document::new();
    matching_fields(active_image, identity, &mut match_doc);
    let mut live_filter = doc! {
        "kind": "reservation",
        "machine": lane_channel(lane),
        "record.payload.home.receipt.native_authority": { "$type": "object" },
        "state": { "$in": ["preparing", "installing", "ready"] },
        "record.ownership": Bson::Null,
    };
    live_filter.extend(match_doc.clone());
    retire_with_fenced_recount(
        port,
        lane,
        active_image,
        identity,
        desired,
        live_filter,
        match_doc,
        "prepared_target_surplus",
        |rows, at| {
            rows.sort_by(|l, r| {
                l.get_str("_id")
                    .unwrap_or_default()
                    .cmp(r.get_str("_id").unwrap_or_default())
            });
            if rows.len() <= desired {
                return Vec::new();
            }
            rows[desired..]
                .iter()
                .rev()
                .filter_map(|row| eligible_ready_candidate(row, at))
                .collect()
        },
    )
    .await
}
