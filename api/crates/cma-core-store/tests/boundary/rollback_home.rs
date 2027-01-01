use super::cold_receiver::{context, native_home};
use super::home_dispatch::{receipt, recorded_answer, sent_row, unbound_home};
use super::retained_decisions::sandbox;
use super::retained_revive_readback::unreachable_session;
use cma_core_store::create_rollback::home_dispatch::{
    cold_home_dispatch, HOME_ACK, HOME_DISPATCH, HOME_SINGLE_SEND_ORIGIN,
};
use cma_core_store::create_rollback::rollback_home::{
    confirm_unknown_rollback, verify_rollback_home,
};
use cma_core_store::create_rollback::rollback_home_rules::settled_rollback;
use cma_core_store::create_rollback::terminal_receipt::{
    CreateRollbackState, RollbackRecordDecoder, DETACHED_AUTHORITY,
};
use cma_core_store::create_rollback::DetachedHomeAuthority;
use cma_core_store::sandbox_storage::operation_readback::OperationCommitReadback;
use cma_operation_runner::fenced_timeout::Confirmed;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Sandbox, SandboxHome, SandboxStoreError};
use mongodb::bson::{deserialize_from_document, doc, serialize_to_document, Bson, Document};
use mongodb::ClientSession;

/// Answers an uncertain commit with one retained row.
struct Retained(Document);

impl OperationCommitReadback for Retained {
    fn read_operation_commit<'a>(
        &'a self,
        _session: &'a ClientSession,
        predicate: Document,
        _error: mongodb::error::Error,
    ) -> BoxFuture<'a, Result<Document, SandboxStoreError>> {
        assert_eq!(predicate, doc! {"_id": "sandbox"});
        Box::pin(async { Ok(self.0.clone()) })
    }
}

const DECODER: RollbackRecordDecoder = RollbackRecordDecoder {
    require_schema: |_| Ok(()),
    read_lease: |row| {
        let stored = row.get_document("op_lease").unwrap();
        Ok(Some(deserialize_from_document(stored.clone()).unwrap()))
    },
};

#[tokio::test]
async fn an_uncertain_rollback_is_confirmed_from_its_row() {
    let (_database, _store, session) = unreachable_session().await;
    let lease = context(OpExecPhase::FencingRollback).lease;
    let row = |fence: i64| {
        doc! {
            "status": "failed",
            "record": {"status": "failed"},
            "op_lease": serialize_to_document(&lease).unwrap(),
            "op_terminal_result": {"op_fence": fence, "sha256": "a".repeat(64)},
        }
    };
    for (fence, confirmed) in [(8, true), (7, false)] {
        let result = confirm_unknown_rollback(
            &Retained(row(fence)),
            &session,
            &lease,
            &doc! {"_id": "sandbox"},
            None,
            mongodb::error::Error::custom("uncertain"),
            DECODER,
        )
        .await;
        if confirmed {
            assert_eq!(result.unwrap(), Confirmed::Replayed(()));
        } else {
            assert!(matches!(result, Err(SandboxStoreError::Corrupt(_))));
        }
    }
}

#[test]
fn only_an_open_create_goes_on() {
    for (state, settled) in [
        (CreateRollbackState::Continue, None),
        (CreateRollbackState::Superseded, Some(Confirmed::Superseded)),
        (CreateRollbackState::StaleFence, Some(Confirmed::StaleFence)),
        (CreateRollbackState::Replayed, Some(Confirmed::Replayed(()))),
    ] {
        assert_eq!(settled_rollback(state), settled);
    }
}

fn with_home(home: Option<SandboxHome>) -> Sandbox {
    let mut parent = sandbox();
    parent.lifecycle.home = home.map(Box::new);
    parent
}

fn detached_authority(home: &SandboxHome) -> DetachedHomeAuthority {
    let attachment = home.attachment().unwrap();
    let origin = attachment.receipt.native_authority.as_deref().unwrap();
    DetachedHomeAuthority {
        claim_name: origin.claim.name.clone(),
        claim_uid: origin.claim.uid.clone(),
        sandbox_name: origin.claim.sandbox_name.clone().unwrap(),
        sandbox_uid: origin.sandbox_uid.clone(),
        pvc_name: attachment.receipt.storage_reference.clone(),
        pvc_uid: origin.pvc_uid.clone(),
        pool_id: origin.claim.request.pool.config_sha256.clone(),
        image: origin.claim.request.pool.spec.image.uri.clone(),
        home_receipt: attachment.receipt.clone(),
        home_attachment: attachment,
    }
}

#[test]
fn a_rollback_keeps_the_home_that_its_row_proves() {
    let ctx = context(OpExecPhase::FencingRollback);
    let mut prepared = ctx.clone();
    prepared.lease.op_kind = MajorOpKind::ClaimPreparedSandbox;
    let home = unbound_home();
    let waiting = with_home(Some(home.clone()));
    let mut bound_home = home.clone();
    bound_home.receipt = Some(receipt(&home.request));
    let bound = with_home(Some(bound_home));
    let mut released_home = home.clone();
    released_home.released = true;
    let released = with_home(Some(released_home));
    let empty = with_home(None);

    let sent = sent_row(&home);
    let mut answered = sent.clone();
    answered.insert(HOME_ACK, recorded_answer(&home.request, &ctx.lease.op_id));
    let mut historical = sent.clone();
    historical.remove(HOME_SINGLE_SEND_ORIGIN);
    historical.insert(
        HOME_DISPATCH,
        cold_home_dispatch(&ctx, &home.request).unwrap(),
    );
    let mut foreign = sent.clone();
    foreign.insert(HOME_DISPATCH, doc! {"op_id": "other"});
    let unsent = Document::new();

    for (name, row, parent, failed, kept) in [
        ("waiting", &sent, &waiting, &waiting, true),
        ("late receipt", &sent, &waiting, &bound, true),
        ("recorded answer", &answered, &waiting, &bound, true),
        ("lost answer", &answered, &waiting, &waiting, false),
        (
            "historical without receipt",
            &historical,
            &waiting,
            &waiting,
            false,
        ),
        (
            "historical with receipt",
            &historical,
            &waiting,
            &bound,
            true,
        ),
        ("foreign marker", &foreign, &waiting, &bound, false),
        ("unsent and pending", &unsent, &waiting, &bound, false),
        ("unsent and released", &unsent, &waiting, &released, true),
        ("sent and released", &sent, &waiting, &released, false),
        ("already bound", &foreign, &bound, &bound, true),
        ("no home", &unsent, &empty, &empty, true),
        ("stray marker", &sent, &empty, &empty, false),
    ] {
        let result = verify_rollback_home(row, parent, failed, &ctx, None);
        if kept {
            result.unwrap_or_else(|error| panic!("{name}: {error}"));
        } else {
            assert!(matches!(result, Err(SandboxStoreError::Conflict)), "{name}");
        }
    }
    // Only a cold Create reads the recorded answer. A prepared claim has no
    // cold allocation, so its marker is refused without reading the answer.
    let mut undecodable = sent;
    undecodable.insert(HOME_ACK, doc! {});
    assert!(matches!(
        verify_rollback_home(&undecodable, &waiting, &waiting, &ctx, None),
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert!(matches!(
        verify_rollback_home(&undecodable, &waiting, &waiting, &prepared, None),
        Err(SandboxStoreError::InvalidTransaction(_))
    ));

    let mut detached_home = native_home(&ctx.sandbox_id);
    detached_home.native_pool = None;
    let authority = detached_authority(&detached_home);
    let mut other = authority.clone();
    other.pool_id = "other".into();
    let stored = Bson::Document(serialize_to_document(&authority).unwrap());
    let kept = with_home(Some(detached_home));
    let row = |stored: Option<&Bson>, sent: bool| {
        let mut row = Document::new();
        if let Some(stored) = stored {
            row.insert(DETACHED_AUTHORITY, stored.clone());
        }
        if sent {
            row.insert(HOME_DISPATCH, doc! {});
        }
        row
    };
    let pooled = with_home(Some(native_home(&ctx.sandbox_id)));
    let text = Bson::String("authority".into());
    for (name, row, failed, expected, matches) in [
        (
            "exact",
            row(Some(&stored), false),
            &kept,
            Some(&authority),
            true,
        ),
        (
            "another",
            row(Some(&stored), false),
            &kept,
            Some(&other),
            false,
        ),
        ("unexpected", row(Some(&stored), false), &kept, None, false),
        ("lost", row(None, false), &kept, Some(&authority), false),
        (
            "malformed",
            row(Some(&text), false),
            &kept,
            Some(&authority),
            false,
        ),
        (
            "sent",
            row(Some(&stored), true),
            &kept,
            Some(&authority),
            false,
        ),
        (
            "pooled",
            row(Some(&stored), false),
            &pooled,
            Some(&authority),
            false,
        ),
        (
            "missing",
            row(Some(&stored), false),
            &empty,
            Some(&authority),
            false,
        ),
        (
            "other",
            row(Some(&stored), false),
            &bound,
            Some(&authority),
            false,
        ),
    ] {
        let result = verify_rollback_home(&row, &empty, failed, &ctx, expected);
        if matches {
            result.unwrap_or_else(|error| panic!("{name}: {error}"));
        } else {
            assert!(matches!(result, Err(SandboxStoreError::Conflict)), "{name}");
        }
    }
    let wrong = Bson::Document(doc! {"wrong": true});
    assert!(matches!(
        verify_rollback_home(
            &row(Some(&wrong), false),
            &empty,
            &kept,
            &ctx,
            Some(&authority)
        ),
        Err(SandboxStoreError::Corrupt(_))
    ));
}
