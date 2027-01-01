//! Four-record fenced generation-mismatch and surplus retirement for `MongoPreparedBufferPort`.

use std::future::Future;

use cma_pools::spare_retirement::{
    recount_spares, retiring_spares, StoredSpare, SPARE_RETIREMENT_ATTEMPTS,
};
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

// formal: blocked — Read the stored fields of one spare. A field that is missing or has another type stays empty. | mongodb::bson::Document | cma_pools::spare_retirement::retiring_spares decides over the stored states, revisions and lease. | store::warm_pools_v2::prepared_surplus::tests::a_stored_spare_is_read_field_by_field
fn stored_spare(row: &Document) -> StoredSpare<'_> {
    let record = row.get_document("record").ok();
    let payload = record.and_then(|record| record.get_document("payload").ok());
    let owner = record.and_then(|record| record.get("ownership"));
    let lease_until = row.get_str("lease_until").ok();
    StoredSpare {
        id: row.get_str("_id").ok(),
        state: row.get_str("state").ok(),
        owned: !matches!(owner, None | Some(Bson::Null)),
        payload_state: payload.and_then(|payload| payload.get_str("state").ok()),
        revision: row.get_i64("revision").ok(),
        payload_revision: payload.and_then(|payload| payload.get_i64("revision").ok()),
        lease_until,
        lease_is_time: lease_until
            .and_then(layer2_core::seconds_from_rfc3339)
            .is_some(),
    }
}

/// The spares that go at `at`, with the rows of the highest `_id`s first.
// formal: blocked — Order the rows by `_id` and carry the stored token and Home of each chosen row. | mongodb::bson::Document | cma_pools::spare_retirement::retiring_spares fixes the whole list, and every chosen place lies in the rows. | store::warm_pools_v2::prepared_surplus::tests::the_highest_ids_above_the_kept_rows_go_first
fn ready_candidates(rows: &mut [Document], kept: usize, at: &str) -> Vec<ReadyCandidate> {
    rows.sort_by(|l, r| {
        l.get_str("_id")
            .unwrap_or_default()
            .cmp(r.get_str("_id").unwrap_or_default())
    });
    let spares: Vec<_> = rows.iter().map(stored_spare).collect();
    retiring_spares(&spares, kept, at)
        .into_iter()
        .map(|spare| {
            let row = &rows[spare.position];
            ReadyCandidate {
                id: spare.id.to_owned(),
                revision: spare.revision,
                lease_token: row.get("lease_token").cloned().unwrap_or(Bson::Null),
                home: crate::store::outbox_debts::prepared_home_from_doc(row),
            }
        })
        .collect()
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

/// Run one counting attempt, and run it again while the rule asks for another one.
// formal: blocked — Wait for the attempt and hand its stored conflict reason to the rule. | core::future::Future | cma_pools::spare_retirement::recount_spares compares the reason and the number of the attempt after every failure. The failure keeps its own text. | store::warm_pools_v2::prepared_surplus::tests::only_a_lost_write_is_counted_again
async fn counted_again<F, Fut>(mut attempt: F) -> Result<usize, String>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<usize, WarmPoolV2StoreError>>,
{
    for number in 0..SPARE_RETIREMENT_ATTEMPTS {
        match attempt().await {
            Ok(retired) => return Ok(retired),
            Err(error) => {
                if !recount_spares(number, error.conflict_reason()) {
                    return Err(error.to_string());
                }
            }
        }
    }
    Err("prepared retirement CAS retries exhausted".into())
}

// formal: blocked — Fence, count and retire in one transaction. | mongodb::ClientSession | cma_pools::spare_retirement::retiring_spares chooses the rows, and each write names the revision and the lease that were read. | store::warm_pools_v2::prepared_surplus::tests::spares_above_the_wanted_number_retire_from_the_highest_id
async fn retire_with_fenced_recount(
    port: &MongoPreparedBufferPort,
    lane: WarmPoolLane,
    active_image: &str,
    identity: &PreparedPoolIdentity,
    desired: usize,
    base_query: Document,
    extra_filter: Document,
    reason: &'static str,
    kept: usize,
) -> Result<usize, String> {
    let target_i32 = i32::try_from(desired).map_err(|error| error.to_string())?;
    let (release, released_lane) = port.current_release(lane, active_image)?;

    let (release, base_query, extra_filter) = (&release, &base_query, &extra_filter);

    counted_again(|| async move {
        let at = &now_rfc3339();
        let now_ms = DateTime::now().timestamp_millis();
        port.pools()
            .run_snapshot_tx(|session, _| {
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
                    let candidates = ready_candidates(&mut rows, kept, at);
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
            .await
    })
    .await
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
        0,
    )
    .await
}

/// Atomically fence all four authority records, recount matching unowned live
/// stock, retain the lowest `_id`s, and mark eligible `Ready` excess from the
/// highest `_id`s as `Retiring` with expired-lease and revision CAS guards.
// formal: blocked — Name the live spares of this release and pool and how many of them stay. | mongodb::bson::Document | cma_pools::spare_retirement::retiring_spares names every spare that goes. | store::warm_pools_v2::prepared_surplus::tests::spares_above_the_wanted_number_retire_from_the_highest_id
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
        desired,
    )
    .await
}

#[cfg(test)]
mod tests {
    use std::{
        future::ready,
        sync::{Arc, Mutex},
    };

    use layer3_adapter::{
        codex::{CodexAdapter, CodexSandboxSpec},
        hosted::InMemoryHostedBackend,
        PinnedReleasedRuntime,
    };
    use mongodb::{
        event::{command::CommandEvent, EventHandler},
        options::ClientOptions,
        Client,
    };

    use super::*;
    use crate::{
        sandbox::native_prepared::PreparedPlans,
        store::{
            warm_pools_v2::{
                documents::encode_target, migrate_test_db, synthetic_pool_target,
                MongoWarmPoolV2Store, WarmPoolV2Store as _,
            },
            MongoSandboxStore,
        },
    };
    use layer2_core::warm_pool::{WarmPoolMode, WarmPoolStatus};

    const AT: &str = "2027-01-01T00:00:10Z";

    fn stored() -> Document {
        doc! {
            "_id": "spare-1",
            "state": "ready",
            "revision": 3_i64,
            "lease_until": "2027-01-01T00:00:09Z",
            "lease_token": "token",
            "record": {
                "ownership": Bson::Null,
                "payload": { "state": "ready", "revision": 3_i64 },
            },
        }
    }

    fn only(row: Document) -> Option<ReadyCandidate> {
        ready_candidates(&mut [row], 0, AT).pop()
    }

    #[test]
    fn a_stored_spare_is_read_field_by_field() {
        let candidate = only(stored()).unwrap();
        assert_eq!(candidate.id, "spare-1");
        assert_eq!(candidate.revision, 3);
        assert_eq!(candidate.lease_token, Bson::from("token"));
        assert!(candidate.home.is_none());

        let mut unowned = stored();
        unowned
            .get_document_mut("record")
            .unwrap()
            .remove("ownership");
        unowned.remove("lease_token");
        let candidate = only(unowned).unwrap();
        assert_eq!(candidate.lease_token, Bson::Null);

        for (field, value) in [
            ("state", Bson::from("installing")),
            ("revision", Bson::from(4_i64)),
            ("revision", Bson::from(3_i32)),
            ("lease_until", Bson::from("2027-01-01T00:00:11Z")),
            ("lease_until", Bson::from("2027-01-01")),
            ("lease_until", Bson::Null),
            ("_id", Bson::Null),
            ("record", Bson::Null),
        ] {
            let mut row = stored();
            row.insert(field, value.clone());
            assert!(only(row).is_none(), "{field} {value}");
        }
        let mut owned = stored();
        owned
            .get_document_mut("record")
            .unwrap()
            .insert("ownership", doc! { "owner": "someone" });
        assert!(only(owned).is_none());
        for (field, value) in [
            ("state", Bson::from("retiring")),
            ("revision", Bson::from(2_i64)),
        ] {
            let mut row = stored();
            row.get_document_mut("record")
                .unwrap()
                .get_document_mut("payload")
                .unwrap()
                .insert(field, value.clone());
            assert!(only(row).is_none(), "payload {field} {value}");
        }
    }

    #[test]
    fn the_highest_ids_above_the_kept_rows_go_first() {
        let named = |id: &str, token: &str| {
            let mut row = stored();
            row.insert("_id", id);
            row.insert("lease_token", token);
            row
        };
        let mut held = named("spare-3", "third");
        held.insert("state", "installing");
        let rows = [
            named("spare-2", "second"),
            named("spare-4", "fourth"),
            named("spare-1", "first"),
            held,
        ];
        let gone = |kept| -> Vec<(String, Bson)> {
            ready_candidates(&mut rows.clone(), kept, AT)
                .into_iter()
                .map(|spare| (spare.id, spare.lease_token))
                .collect()
        };
        let spare = |id: &str, token: &str| (id.to_owned(), Bson::from(token));
        assert_eq!(
            gone(0),
            [
                spare("spare-4", "fourth"),
                spare("spare-2", "second"),
                spare("spare-1", "first"),
            ]
        );
        assert_eq!(
            gone(1),
            [spare("spare-4", "fourth"), spare("spare-2", "second")]
        );
        assert_eq!(gone(3), [spare("spare-4", "fourth")]);
        assert!(gone(4).is_empty());
    }

    #[tokio::test]
    async fn only_a_lost_write_is_counted_again() {
        const LOST: &str = "surplus_cas_lost";
        const MOVED: &str = "prepared_target_changed";
        // An invalid record with the text of a lost write is no lost write.
        const DAMAGED: &str = "damaged";
        let error = |reason| match reason {
            DAMAGED => WarmPoolV2StoreError::Invalid(LOST),
            reason => WarmPoolV2StoreError::Conflict(reason),
        };
        let text = |reason| error(reason).to_string();
        for (answers, expected, runs) in [
            (vec![Ok(2)], Ok(2), 1),
            (vec![Err(LOST), Err(LOST), Ok(1)], Ok(1), 3),
            (vec![Err(MOVED), Ok(1)], Err(text(MOVED)), 1),
            (vec![Err(LOST), Err(MOVED), Ok(1)], Err(text(MOVED)), 2),
            (vec![Err(DAMAGED), Ok(1)], Err(text(DAMAGED)), 1),
            (vec![Err(LOST), Err(DAMAGED), Ok(1)], Err(text(DAMAGED)), 2),
            (
                vec![Err(LOST); SPARE_RETIREMENT_ATTEMPTS + 1],
                Err(text(LOST)),
                SPARE_RETIREMENT_ATTEMPTS,
            ),
        ] {
            let mut given = answers.iter().copied();
            let mut ran = 0;
            let result = counted_again(|| {
                ran += 1;
                ready(given.next().unwrap().map_err(error))
            })
            .await;
            assert_eq!((result, ran), (expected, runs), "{answers:?}");
        }
    }

    const IMAGE: &str = "example.invalid/agent@sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn live_spare(id: &str, state: &str, pool: &str, lease_until: &str) -> Document {
        let pool = doc! {
            "config_sha256": pool,
            "template_name": "template-1",
            "uid": "pool-uid-1",
            "template_uid": "template-uid-1",
        };
        let claim = doc! { "request": { "pool": pool } };
        doc! {
            "_id": id,
            "kind": "reservation",
            "state": state,
            "revision": 3_i64,
            "lease_until": lease_until,
            "lease_token": Bson::Null,
            "record": {
                "ownership": Bson::Null,
                "plan": { "warm": { "runtime_version": IMAGE } },
                "payload": {
                    "state": state,
                    "revision": 3_i64,
                    "home": { "receipt": { "native_authority": { "claim": claim } } },
                },
            },
        }
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
    async fn spares_above_the_wanted_number_retire_from_the_highest_id() {
        const PAST: &str = "2020-01-01T00:00:00Z";
        let lane = WarmPoolLane::Agent;
        let (pool, other_pool) = ("b".repeat(64), "c".repeat(64));
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
        let written = Arc::new(Mutex::new(Vec::new()));
        let seen = written.clone();
        let mut options = ClientOptions::parse(uri).await.unwrap();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            let CommandEvent::Started(event) = event else {
                return;
            };
            let collection = event.command.get_str("update");
            if !collection.is_ok_and(|name| name == "native_prepared_sandboxes") {
                return;
            }
            for update in event.command.get_array("updates").unwrap() {
                let filter = update.as_document().unwrap().get_document("q").unwrap();
                let id = filter.get_str("_id").unwrap().to_owned();
                seen.lock().unwrap().push(id);
            }
        }));
        let client = Client::with_options(options).unwrap();
        let name = format!("prepared_surplus_{}", uuid::Uuid::new_v4().simple());
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let released = PinnedReleasedRuntime::new(IMAGE, None);
        let store = Arc::new(store.with_released_runtime(Arc::new(released)));
        let database = client.database(&name);
        migrate_test_db(&database).await;
        let pools = Arc::new(MongoWarmPoolV2Store::for_sandbox_store(&store, "test"));
        let now = DateTime::now().timestamp_millis();
        let lanes = pools
            .bootstrap_seed_lane_releases(Some(IMAGE), None, now)
            .await
            .unwrap();
        let identity = PreparedPoolIdentity {
            release_seq: lanes[0].release.release_seq,
            pool_id: Some(pool.clone()),
            template_name: Some("template-1".into()),
            pool_uid: Some("pool-uid-1".into()),
            template_uid: Some("template-uid-1".into()),
        };
        pools
            .lane_releases
            .update_one(
                doc! { "_id": lane.as_str() },
                doc! { "$set": { "active_default_pool_id": &pool } },
            )
            .await
            .unwrap();
        let mut target = encode_target(&synthetic_pool_target(
            lane,
            &pool,
            IMAGE,
            WarmPoolMode::LaneDefault,
            WarmPoolStatus::Active,
            now,
        ))
        .unwrap();
        target.insert(
            "binding",
            doc! {
                "template_name": "template-1",
                "uid": "pool-uid-1",
                "template_uid": "template-uid-1",
            },
        );
        pools.targets.insert_one(target).await.unwrap();
        let port = MongoPreparedBufferPort::for_sandbox_store(
            store.clone(),
            pools.clone(),
            PreparedPlans {
                agent: None,
                machine: None,
            },
            Arc::new(CodexAdapter::with_backend(
                InMemoryHostedBackend::default(),
                CodexSandboxSpec::default(),
            )),
            "test",
        );
        let target_id = target_document_id(lane);
        store
            .native_prepared
            .replace_one(
                doc! { "_id": target_id },
                doc! { "_id": target_id, "kind": "target", "target": 2_i32, "fence": 0_i64 },
            )
            .upsert(true)
            .await
            .unwrap();
        store
            .native_prepared
            .insert_many([
                live_spare("spare-3", "ready", &pool, PAST),
                live_spare("spare-5", "ready", &pool, PAST),
                live_spare("spare-1", "ready", &pool, PAST),
                live_spare("spare-6", "ready", &other_pool, PAST),
                live_spare("spare-4", "ready", &pool, "2999-01-01T00:00:00Z"),
                live_spare("spare-2", "installing", &pool, PAST),
            ])
            .await
            .unwrap();
        let wrote = || std::mem::take(&mut *written.lock().unwrap());
        wrote();

        let moved = retire_surplus_slots(&port, lane, IMAGE, &identity, 1).await;
        let changed = WarmPoolV2StoreError::Conflict("prepared_target_changed");
        assert_eq!(moved, Err(changed.to_string()));
        assert!(wrote().is_empty(), "a changed target retires nothing");

        let retired = retire_surplus_slots(&port, lane, IMAGE, &identity, 2).await;
        assert_eq!(retired, Ok(2));
        assert_eq!(
            wrote(),
            ["spare-5", "spare-3"],
            "the highest _id goes first"
        );

        let replaced = retire_generation_mismatched_slots(&port, lane, IMAGE, &identity, 2).await;
        assert_eq!(replaced, Ok(1));
        assert_eq!(wrote(), ["spare-6"], "only the spare of another pool");

        for (id, state, reason) in [
            ("spare-1", "ready", None),
            ("spare-2", "installing", None),
            ("spare-3", "retiring", Some("prepared_target_surplus")),
            ("spare-4", "ready", None),
            ("spare-5", "retiring", Some("prepared_target_surplus")),
            ("spare-6", "retiring", Some("lane_generation_changed")),
        ] {
            let row = store.native_prepared.find_one(doc! { "_id": id }).await;
            let row = row.unwrap().unwrap();
            let payload = row.get_document("record").unwrap();
            let payload = payload.get_document("payload").unwrap();
            let revision = if reason.is_some() { 4 } else { 3 };
            for part in [&row, payload] {
                assert_eq!(part.get_str("state").unwrap(), state, "{id}");
                assert_eq!(part.get_i64("revision").unwrap(), revision, "{id}");
            }
            assert_eq!(row.get_str("retire_reason").ok(), reason, "{id}");
        }
        let fenced = store.native_prepared.find_one(doc! { "_id": target_id });
        let fenced = fenced.await.unwrap().unwrap();
        assert_eq!(
            fenced.get_i64("fence").unwrap(),
            2,
            "one fence for each pass"
        );
        database.drop().await.unwrap();
    }
}
