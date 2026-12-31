//! Decode and validate the stored Create rollback receipt without starting a transaction.

use super::{
    rules::{
        detached_cleanup_member_matches, detached_home_route, detached_stored_home,
        ordinary_home_route, DetachedStoredHome, OrdinaryHomeRoute, RollbackHomeCandidate,
    },
    terminal_custody::{
        create_cleanup_read, create_status_projection, create_terminal_custody,
        create_terminal_predicate, settled_create_read, CreateCleanupRead, CreateStatusError,
        SettledCreateRead,
    },
    DetachedHomeAuthority, RollbackHome,
};
use crate::{work_schema::sandbox_terminal_receipt_fence, CoreStore};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    Sandbox, SandboxHome, SandboxStatus, SandboxStoreError,
};
use layer2_core::SandboxId;
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use mongodb::{
    bson::{self, doc, Bson, Document},
    options::ReadConcern,
    ClientSession,
};

pub const DETACHED_AUTHORITY: &str = "warm_pool_v2_detached_authority";
pub use super::terminal_custody::PREPARED_CLAIM_CLEANUP;

// formal: core — Encode the ordered terminal equality terms. | BSON Document | create_rollback::terminal_custody::create_terminal_predicate
pub fn predicate(mut replay: Document) -> Document {
    // The receipt digest does not prove the current rollback status and phase.
    let plan = create_terminal_predicate();
    let terms = plan
        .terms
        .map(|(field, value)| doc! { (plan.equality): [field, value] });
    replay.insert(
        plan.expression,
        doc! { (plan.conjunction): Vec::from(terms) },
    );
    replay
}

// formal: core — Decode the selected status and preserve corruption precedence. | BSON and Serde | create_rollback::terminal_custody::create_status_projection
pub fn status(row: &Document) -> Result<SandboxStatus, SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt("invalid Sandbox status".into());
    let top_level = row.get_str("status").ok();
    let record_status = top_level.and_then(|_| {
        row.get_document("record")
            .and_then(|record| record.get_str("status"))
            .ok()
    });
    let tag = create_status_projection(top_level, record_status).map_err(|error| match error {
        CreateStatusError::InvalidStatus => invalid(),
        CreateStatusError::InvalidRecord => {
            SandboxStoreError::Corrupt("invalid Sandbox record status".into())
        }
        CreateStatusError::Disagrees => {
            SandboxStoreError::Corrupt("Sandbox query status disagrees with its record".into())
        }
    })?;
    bson::deserialize_from_bson(Bson::String(tag.to_owned())).map_err(|_| invalid())
}

// formal: open — Bind the observed Home and reject incompatible release or cleanup authority. | checks::create_rollback::rollback_home_requires_exact_custody
pub fn bind_rollback_home(
    failed: &mut Sandbox,
    kind: MajorOpKind,
    observed_home: Option<RollbackHome>,
    detached_home: Option<&DetachedHomeAuthority>,
    claim_cleanup: Option<&NativePoolCleanup>,
) -> Result<(), SandboxStoreError> {
    let detached = detached_home.map(|home| (home, home.home_receipt.native_authority.as_deref()));
    if let Some((detached, origin)) = detached_home_route(kind, observed_home.is_some(), detached)
        .map_err(|()| SandboxStoreError::Conflict)?
    {
        match detached_stored_home(rollback_home_candidate(failed)) {
            DetachedStoredHome::Install => {
                failed.lifecycle.home = Some(Box::new(SandboxHome {
                    request: detached.home_attachment.request.clone(),
                    receipt: Some(detached.home_receipt.clone()),
                    released: false,
                    native_pool: None,
                }));
            }
            DetachedStoredHome::CheckRequest(home) => {
                if home.request != detached.home_attachment.request {
                    return Err(SandboxStoreError::Conflict);
                }
                home.bind(detached.home_receipt.clone())
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            }
            DetachedStoredHome::CheckReceipt(home) => {
                if home.receipt.as_ref() != Some(&detached.home_receipt) {
                    return Err(SandboxStoreError::Conflict);
                }
            }
            DetachedStoredHome::Conflict => return Err(SandboxStoreError::Conflict),
        }
        let cleanup = claim_cleanup.ok_or(SandboxStoreError::Conflict)?;
        if cleanup.claim.as_ref() != Some(&origin.claim) {
            return Err(SandboxStoreError::Conflict);
        }
        if !cleanup.members.iter().any(|member| {
            detached_cleanup_member_matches(
                (&member.name, &member.uid),
                (&detached.sandbox_name, &origin.sandbox_uid),
            )
        }) {
            return Err(SandboxStoreError::Conflict);
        }
        return Ok(());
    }
    let current = rollback_home_candidate(failed);
    let observed = observed_home.map(|observation| match observation {
        RollbackHome::Observed(receipt) => Some(receipt),
        RollbackHome::Outstanding => None,
    });
    match ordinary_home_route(current, observed) {
        OrdinaryHomeRoute::Bind(home, receipt) => home
            .bind(*receipt)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
        OrdinaryHomeRoute::Release(home) => home.released = true,
        OrdinaryHomeRoute::Keep => {}
        OrdinaryHomeRoute::Conflict => return Err(SandboxStoreError::Conflict),
    }
    if let Some(cleanup) = claim_cleanup {
        let native = failed
            .lifecycle
            .home
            .as_deref_mut()
            .and_then(|home| home.native_pool.as_deref_mut())
            .filter(|native| cleanup.request == native.request)
            .ok_or(SandboxStoreError::Conflict)?;
        native.cleanup = Some(cleanup.clone());
    }
    Ok(())
}

// formal: no decision — Borrow the original Home and record the presence of its two attachments.
fn rollback_home_candidate(
    failed: &mut Sandbox,
) -> Option<RollbackHomeCandidate<&mut SandboxHome>> {
    failed
        .lifecycle
        .home
        .as_deref_mut()
        .map(|home| RollbackHomeCandidate {
            released: home.released,
            has_receipt: home.receipt.is_some(),
            has_native_pool: home.native_pool.is_some(),
            home,
        })
}

// formal: open — The exact cleanup selector is verified. Whole BSON document comparison against the typed cleanup encoding still needs verification. | create_rollback::terminal_custody::create_cleanup_read
pub fn validate_cleanup<'a>(
    row: &'a Document,
    kind: MajorOpKind,
    cleanup: Option<&NativePoolCleanup>,
) -> Result<Option<(&'static str, &'a Document)>, SandboxStoreError> {
    let (path, recorded, cleanup) =
        match create_cleanup_read(kind, row.contains_key(DETACHED_AUTHORITY), cleanup) {
            CreateCleanupRead::Absent => return Ok(None),
            CreateCleanupRead::Required => return Err(SandboxStoreError::Conflict),
            CreateCleanupRead::Prepared { cleanup, field } => {
                (field, row.get_document(field), cleanup)
            }
            CreateCleanupRead::Journal {
                cleanup,
                posts,
                claim,
                field,
                path,
            } => (
                path,
                row.get_document(posts)
                    .and_then(|posts| posts.get_document(claim))
                    .and_then(|claim| claim.get_document(field)),
                cleanup,
            ),
        };
    let recorded = recorded.map_err(|_| SandboxStoreError::Conflict)?;
    let expected = mongodb::bson::serialize_to_document(cleanup)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    if recorded == &expected {
        Ok(Some((path, recorded)))
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

/// Use the existing application decoders while their full row schema moves.
#[derive(Clone, Copy)]
pub struct RollbackRecordDecoder {
    pub require_schema: fn(&Document) -> Result<(), String>,
    pub read_lease: fn(&Document) -> Result<Option<ActiveOpLease>, SandboxStoreError>,
}

/// The result of comparing retained terminal evidence to the requested lease.
pub enum CreateRollbackState {
    Continue,
    Superseded,
    StaleFence,
    Replayed,
}

// formal: open — The retained status, exact lease and fence confirmation is verified. The subsequent cleanup comparison still needs verification. | create_rollback::terminal_custody::create_terminal_custody
pub fn confirm_terminal_replay(
    row: &Document,
    expected: &ActiveOpLease,
    cleanup: Option<&NativePoolCleanup>,
    decoder: RollbackRecordDecoder,
) -> Result<(), SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt("invalid settled Create rollback custody".into());
    (decoder.require_schema)(row).map_err(SandboxStoreError::Corrupt)?;
    let status = status(row)?;
    let lease = (decoder.read_lease)(row)?.ok_or_else(invalid)?;
    let fence = sandbox_terminal_receipt_fence(row)?;
    if !create_terminal_custody(status, &lease, expected, fence) {
        return Err(invalid());
    }
    validate_cleanup(row, expected.op_kind, cleanup)?;
    Ok(())
}

/// Classify a terminal parent without starting a transaction or writing a row.
impl CoreStore {
    // formal: open — The first read and exact confirmation are verified. Full cleanup comparison still needs verification. | create_rollback::terminal_custody::settled_create_read
    pub async fn read_settled_create_rollback(
        &self,
        session: &mut ClientSession,
        sandbox_id: &SandboxId,
        expected: &ActiveOpLease,
        replay: &Document,
        cleanup: Option<&NativePoolCleanup>,
        decoder: RollbackRecordDecoder,
    ) -> Result<CreateRollbackState, SandboxStoreError> {
        let Some(row) = self
            .sandboxes()
            .find_one(doc! {"_id": sandbox_id.as_str()})
            .read_concern(ReadConcern::majority())
            .session(&mut *session)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(CreateRollbackState::Superseded);
        };
        let status = status(&row)?;
        let lease = (decoder.read_lease)(&row)?;
        let receipt_fence = sandbox_terminal_receipt_fence(&row)?;
        match settled_create_read(status, lease.as_ref(), expected, receipt_fence) {
            SettledCreateRead::Superseded => return Ok(CreateRollbackState::Superseded),
            SettledCreateRead::StaleFence => return Ok(CreateRollbackState::StaleFence),
            SettledCreateRead::ContinueProvisioning => return Ok(CreateRollbackState::Continue),
            SettledCreateRead::WrongPhase => {
                return Err(SandboxStoreError::Corrupt(
                    "settled Create rollback has the wrong lease phase".into(),
                ));
            }
            SettledCreateRead::CheckCleanup => {}
        }
        let recorded_cleanup = validate_cleanup(&row, expected.op_kind, cleanup)?;

        // Replay still requires the validated lease, status and cleanup checkpoint.
        let mut observed = doc! {"op_lease": &row["op_lease"], "status": &row["status"]};
        if let Some((path, recorded)) = recorded_cleanup {
            observed.insert(path, recorded);
        }
        let matched = self
            .sandboxes()
            .find_one(doc! {"$and": [replay.clone(), observed]})
            .read_concern(ReadConcern::majority())
            .session(session)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        match matched {
            Some(row) => {
                confirm_terminal_replay(&row, expected, cleanup, decoder)?;
                Ok(CreateRollbackState::Replayed)
            }
            None => Ok(CreateRollbackState::Superseded),
        }
    }
}
