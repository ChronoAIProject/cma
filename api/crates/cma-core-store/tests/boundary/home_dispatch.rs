use super::cold_receiver::context;
use super::retained_revive_readback::unreachable_store;
use cma_core_store::create_rollback::home_dispatch::{
    cold_home_dispatch, replay_dispatch, single_home_dispatch, unbound_original, HomeDispatch,
    HOME_ACK, HOME_DISPATCH, HOME_SINGLE_SEND_ORIGIN,
};
use cma_core_store::create_rollback::home_dispatch_rules::{
    home_answer_write, home_expiry_window, home_send_window, late_answer_plan, HomeAnswerWrite,
    LateAnswerPlan,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{SandboxHome, SandboxStoreError};
use layer3_adapter::{
    HomeProvisionReceipt, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
    HomeVolumeScope,
};
use mongodb::bson::{deserialize_from_document, doc, serialize_to_document, Bson, Document};

pub(super) fn unbound_home() -> SandboxHome {
    SandboxHome {
        request: HomeVolumeRequest {
            scope: Some(HomeVolumeScope::from_authority("provider", &["cluster"]).unwrap()),
            volume_id: "home_volume".into(),
            sandbox_id: context(OpExecPhase::Executing).sandbox_id.to_string(),
            policy: HomeVolumePolicy {
                mode: HomeVolumeMode::LegacySnapshot,
                storage_class: "standard".into(),
                capacity_gib: 8,
                template_name: "template".into(),
                template_generation: "1".into(),
            },
        },
        receipt: None,
        released: false,
        native_pool: None,
    }
}

pub(super) fn receipt(request: &HomeVolumeRequest) -> HomeVolumeReceipt {
    HomeVolumeReceipt {
        native_authority: None,
        volume_id: request.volume_id.clone(),
        request_sha256: request.computed_sha256(),
        storage_reference: "claim".into(),
        storage_generation: "claim-uid".into(),
    }
}

pub(super) fn recorded_answer(request: &HomeVolumeRequest, operation: &str) -> Document {
    doc! {
        "provider_scope": request.scope.as_ref().unwrap().as_str(),
        "home": {
            "request": serialize_to_document(request).unwrap(),
            "receipt": serialize_to_document(&receipt(request)).unwrap(),
        },
        "operation_id": operation,
        "creation_resource_version": "1",
        "creation_response_sha256": "a".repeat(64),
    }
}

/// The row of a Create that sent its one Home request.
pub(super) fn sent_row(home: &SandboxHome) -> Document {
    let ctx = context(OpExecPhase::Executing);
    let marker = single_home_dispatch(cold_home_dispatch(&ctx, &home.request).unwrap());
    doc! {
        HOME_DISPATCH: &marker,
        HOME_SINGLE_SEND_ORIGIN: marker,
        "record": {"lifecycle": {"home": serialize_to_document(home).unwrap()}},
    }
}

#[tokio::test]
async fn a_home_request_is_sent_only_before_the_deadline() {
    assert_eq!(home_send_window(OpExecPhase::Executing), Some("$lt"));
    assert_eq!(home_send_window(OpExecPhase::FencingRollback), None);
    let store = unreachable_store().await;
    let request = unbound_home().request;
    let rollback = context(OpExecPhase::FencingRollback);
    assert!(matches!(
        store.dispatch_cold_home(&rollback, &request).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert!(matches!(
        store
            .dispatch_cold_home(&context(OpExecPhase::Executing), &request)
            .await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    // Only a cold Create without a native volume reads the unanswered request.
    let mut native = request.clone();
    native.policy.mode = HomeVolumeMode::NativeVctFullHomeV2;
    let mut prepared = rollback.clone();
    prepared.lease.op_kind = MajorOpKind::ClaimPreparedSandbox;
    for (ctx, request, window) in [
        (&rollback, &request, Some("$gte")),
        (&rollback, &native, None),
        (&prepared, &request, None),
    ] {
        assert_eq!(
            home_expiry_window(ctx.lease.op_kind, request.policy.is_native_vct()),
            window
        );
        let expired = store.expired_unbound_home(ctx, request).await;
        if window.is_some() {
            assert!(matches!(expired, Err(SandboxStoreError::Unavailable(_))));
        } else {
            assert!(!expired.unwrap());
        }
    }
}

#[test]
fn an_unbound_home_keeps_its_original_sender() {
    let ctx = context(OpExecPhase::FencingRollback);
    let home = unbound_home();
    let row = sent_row(&home);
    assert_eq!(
        unbound_original(&row, &ctx).unwrap(),
        Some(HomeDispatch::Observe)
    );
    let mut answered = row.clone();
    let answer = recorded_answer(&home.request, &ctx.lease.op_id);
    answered.insert(HOME_ACK, &answer);
    let accepted: HomeProvisionReceipt = deserialize_from_document(answer).unwrap();
    assert_eq!(
        unbound_original(&answered, &ctx).unwrap(),
        Some(HomeDispatch::Accepted(Box::new(accepted)))
    );
    type Change = fn(&mut SandboxHome);
    let changes: [Change; 2] = [
        |home| home.released = true,
        |home| home.receipt = Some(receipt(&home.request)),
    ];
    for change in changes {
        let mut changed = home.clone();
        change(&mut changed);
        assert_eq!(unbound_original(&sent_row(&changed), &ctx).unwrap(), None);
    }
    let native = super::cold_receiver::native_home(&ctx.sandbox_id);
    assert_eq!(unbound_original(&sent_row(&native), &ctx).unwrap(), None);
    let plain = cold_home_dispatch(&ctx, &home.request).unwrap();
    for field in [HOME_DISPATCH, HOME_SINGLE_SEND_ORIGIN] {
        let mut changed = row.clone();
        changed.insert(field, &plain);
        assert_eq!(unbound_original(&changed, &ctx).unwrap(), None, "{field}");
        changed.remove(field);
        assert_eq!(unbound_original(&changed, &ctx).unwrap(), None, "{field}");
    }
    let mut homeless = row;
    homeless.insert("record", doc! {"lifecycle": {}});
    assert!(matches!(
        unbound_original(&homeless, &ctx),
        Err(SandboxStoreError::Conflict)
    ));
    homeless.insert("record", doc! {"lifecycle": {"home": {"wrong": true}}});
    assert!(matches!(
        unbound_original(&homeless, &ctx),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn a_later_worker_never_sends_again() {
    let ctx = context(OpExecPhase::Executing);
    let request = unbound_home().request;
    let plain = cold_home_dispatch(&ctx, &request).unwrap();
    let single = single_home_dispatch(plain.clone());
    let answer = recorded_answer(&request, &ctx.lease.op_id);
    let read = |marker: Option<&Document>, answer: Option<Bson>| {
        let mut row = Document::new();
        if let Some(marker) = marker {
            row.insert(HOME_DISPATCH, marker);
        }
        if let Some(answer) = answer {
            row.insert(HOME_ACK, answer);
        }
        replay_dispatch(&row, &plain, &ctx, &request)
    };
    for marker in [&plain, &single] {
        assert_eq!(read(Some(marker), None).unwrap(), HomeDispatch::Observe);
    }
    assert!(matches!(
        read(Some(&single), Some(answer.clone().into())),
        Ok(HomeDispatch::Accepted(_))
    ));
    let foreign = doc! {"op_id": "other"};
    let other = recorded_answer(&request, "other");
    // An undecodable answer is read only behind the exact marker.
    for (marker, answer, corrupt) in [
        (None, None, false),
        (Some(&foreign), None, false),
        (Some(&foreign), Some(Bson::Document(doc! {})), false),
        (Some(&plain), Some(answer.into()), false),
        (Some(&single), Some(other.into()), false),
        (Some(&single), Some(Bson::Null), false),
        (Some(&single), Some(Bson::Document(doc! {})), true),
    ] {
        match read(marker, answer) {
            Err(SandboxStoreError::Conflict) => assert!(!corrupt),
            Err(SandboxStoreError::Corrupt(_)) => assert!(corrupt),
            result => panic!("{result:?}"),
        }
    }
}

#[tokio::test]
async fn an_answer_needs_its_original_request() {
    let store = unreachable_store().await;
    let ctx = context(OpExecPhase::Executing);
    let request = unbound_home().request;
    let decode = |answer| deserialize_from_document::<HomeProvisionReceipt>(answer).unwrap();
    let mut moved = request.clone();
    moved.sandbox_id = "sbx_other".into();
    let mut invalid = recorded_answer(&request, &ctx.lease.op_id);
    invalid.insert("creation_response_sha256", "short");
    for answer in [
        recorded_answer(&request, "other"),
        recorded_answer(&moved, &ctx.lease.op_id),
        invalid,
    ] {
        assert!(matches!(
            store.retain_home_ack(&ctx, "owner", &decode(answer)).await,
            Err(SandboxStoreError::Conflict)
        ));
    }
    let exact = decode(recorded_answer(&request, &ctx.lease.op_id));
    assert!(matches!(
        store.retain_home_ack(&ctx, "owner", &exact).await,
        Err(SandboxStoreError::Unavailable(_))
    ));
}

#[test]
fn a_late_answer_needs_the_fence_that_sent_it() {
    for origin in [0, 5, i64::MAX] {
        assert_eq!(
            late_answer_plan(origin),
            LateAnswerPlan {
                origin,
                failed_terminal: "$eq",
                failed: "$eq",
                retiring: "$gt",
            }
        );
    }
}

#[test]
fn a_refused_answer_conflicts_only_under_its_custody() {
    for (written, held, outcome) in [
        (true, false, HomeAnswerWrite::Applied),
        (true, true, HomeAnswerWrite::Applied),
        (false, true, HomeAnswerWrite::Conflict),
        (false, false, HomeAnswerWrite::Superseded),
    ] {
        assert_eq!(home_answer_write(written, held), outcome);
    }
}
