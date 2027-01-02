//! Decode and validate the stored Create rollback receipt without starting a transaction.

use super::{
    cleanup_record::{cleanup_document, CleanupField},
    rules::{
        detached_cleanup_admitted, detached_home_route, detached_home_step, detached_stored_home,
        home_cleanup_target, ordinary_home_route, DetachedHomeStep, OrdinaryHomeRoute,
        RollbackHomeCandidate,
    },
    terminal_custody::{
        create_cleanup_read, create_status_projection, create_terminal_custody,
        create_terminal_predicate, recorded_cleanup, settled_confirmation, settled_create_read,
        settled_parent, settled_replay, CreateCleanupRead, CreateStatusError, SettledConfirmation,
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

// formal: core — Encode the ordered terminal equality terms. | BSON Document | The rule supplies every term and its order. | create_rollback::terminal_custody::create_terminal_predicate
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

// formal: core — Decode the selected status and preserve corruption precedence. | BSON and Serde | The rule selects the refusal or the decoded status. | create_rollback::terminal_custody::create_status_projection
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

// formal: blocked — Bind, release or keep the Home and record the cleanup of the same request. | Layer 2 SandboxHome and Layer 3 cleanup types without a verified export | Decided by create_rollback::rules::detached_home_route, create_rollback::rules::detached_stored_home, create_rollback::rules::detached_home_step, create_rollback::rules::detached_cleanup_admitted, create_rollback::rules::ordinary_home_route, cma_sandbox_contract::home_receipt::home_receipt_decision and create_rollback::rules::home_cleanup_target. | create_rollback::a_pending_home_refuses_a_receipt_of_another_volume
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
        match detached_home_step(
            detached_stored_home(rollback_home_candidate(failed)),
            &detached.home_attachment.request,
            &detached.home_receipt,
            |home, request| home.request == *request,
            |home, receipt| home.receipt.as_ref() == Some(receipt),
        ) {
            DetachedHomeStep::Install => {
                failed.lifecycle.home = Some(Box::new(SandboxHome {
                    request: detached.home_attachment.request.clone(),
                    receipt: Some(detached.home_receipt.clone()),
                    released: false,
                    native_pool: None,
                }));
            }
            DetachedHomeStep::Bind(home) => home
                .bind(detached.home_receipt.clone())
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
            DetachedHomeStep::Keep => {}
            DetachedHomeStep::Conflict => return Err(SandboxStoreError::Conflict),
        }
        let cleanup = claim_cleanup.map(|cleanup| {
            let members: Vec<_> = cleanup
                .members
                .iter()
                .map(|member| (member.name.as_str(), member.uid.as_str()))
                .collect();
            (cleanup.claim.as_ref(), members)
        });
        if !detached_cleanup_admitted(
            cleanup
                .as_ref()
                .map(|(claim, members)| (*claim, members.as_slice())),
            &origin.claim,
            (&detached.sandbox_name, &origin.sandbox_uid),
            |claim, origin| claim == Some(origin),
        ) {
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
    let native = failed
        .lifecycle
        .home
        .as_deref_mut()
        .and_then(|home| home.native_pool.as_deref_mut());
    if let Some((native, cleanup)) =
        home_cleanup_target(claim_cleanup, native, |cleanup, native| {
            cleanup.request == native.request
        })
        .map_err(|()| SandboxStoreError::Conflict)?
    {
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

// formal: blocked — Observe the actual selected BSON field and return its document. | BSON Document | Match original BSON presence and type before applying create_rollback::cleanup_record::cleanup_document. | create_terminal_custody::wrong_type_cleanup_path_refuses_before_encoding
fn required_cleanup_document<'a>(
    parent: &'a Document,
    field: &str,
) -> Result<&'a Document, SandboxStoreError> {
    let observed = match parent.get(field) {
        None => CleanupField::Missing,
        Some(Bson::Document(document)) => CleanupField::Document(document),
        Some(_) => CleanupField::WrongType,
    };
    cleanup_document(observed).map_err(|_| SandboxStoreError::Conflict)
}

// formal: blocked — Compare the whole selected record with the encoded request. | BSON Document equality and Serde | Decided by create_rollback::terminal_custody::create_cleanup_read, create_rollback::cleanup_record::cleanup_document and create_rollback::terminal_custody::recorded_cleanup. | create_terminal_custody::persisted_cleanup_selects_and_compares_the_original_record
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
                (field, required_cleanup_document(row, field)?, cleanup)
            }
            CreateCleanupRead::Journal {
                cleanup,
                posts,
                claim,
                field,
                path,
            } => (
                path,
                required_cleanup_document(
                    required_cleanup_document(required_cleanup_document(row, posts)?, claim)?,
                    field,
                )?,
                cleanup,
            ),
        };
    let kept = recorded_cleanup(Some(recorded), |recorded| {
        bson::serialize_to_document(cleanup)
            .map(|expected| *recorded == expected)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
    })?;
    kept.map(|recorded| Some((path, recorded)))
        .ok_or(SandboxStoreError::Conflict)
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

// formal: blocked — Read the schema, status and lease, then the custody and the cleanup. | BSON Document and caller decoders | Decided by create_rollback::terminal_custody::settled_confirmation and create_rollback::terminal_custody::create_terminal_custody. | create_terminal_custody::persisted_confirmation_keeps_decode_and_custody_refusals_in_order
pub fn confirm_terminal_replay(
    row: &Document,
    expected: &ActiveOpLease,
    cleanup: Option<&NativePoolCleanup>,
    decoder: RollbackRecordDecoder,
) -> Result<(), SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt("invalid settled Create rollback custody".into());
    (decoder.require_schema)(row).map_err(SandboxStoreError::Corrupt)?;
    let status = status(row)?;
    let lease = (decoder.read_lease)(row)?;
    let confirmation = settled_confirmation(
        lease,
        |lease| {
            let fence = sandbox_terminal_receipt_fence(row)?;
            Ok(create_terminal_custody(status, &lease, expected, fence))
        },
        || validate_cleanup(row, expected.op_kind, cleanup).map(drop),
    );
    match confirmation {
        SettledConfirmation::Confirmed => Ok(()),
        SettledConfirmation::WrongCustody => Err(invalid()),
        SettledConfirmation::Failed(error) => Err(error),
    }
}

/// Classify a terminal parent without starting a transaction or writing a row.
impl CoreStore {
    // formal: blocked — Read the parent, then the same row again under its replay filter. | MongoDB driver and caller decoders | Decided by create_rollback::terminal_custody::settled_parent, create_rollback::terminal_custody::settled_create_read and create_rollback::terminal_custody::settled_replay. | create_terminal_custody::an_unread_parent_settles_nothing
    pub async fn read_settled_create_rollback(
        &self,
        session: &mut ClientSession,
        sandbox_id: &SandboxId,
        expected: &ActiveOpLease,
        replay: &Document,
        cleanup: Option<&NativePoolCleanup>,
        decoder: RollbackRecordDecoder,
    ) -> Result<CreateRollbackState, SandboxStoreError> {
        let row = self
            .sandboxes()
            .find_one(doc! {"_id": sandbox_id.as_str()})
            .read_concern(ReadConcern::majority())
            .session(&mut *session)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let Ok(row) = settled_parent(row) else {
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
        let replayed = settled_replay(matched, |row| {
            confirm_terminal_replay(&row, expected, cleanup, decoder)
        })?;
        Ok(if replayed {
            CreateRollbackState::Replayed
        } else {
            CreateRollbackState::Superseded
        })
    }
}
