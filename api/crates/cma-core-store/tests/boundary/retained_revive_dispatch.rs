use super::retained_decisions::sandbox;
use super::retained_revive_readback::{revive, unreachable_store, NoRows};
use cma_core_store::retained_provider_readback::revive_dispatch::revive_dispatch_from_row;
use cma_core_store::retained_provider_readback::revive_dispatch_rules::{
    dispatch_is_retained, lower_hex_32, revive_dispatch_authorized, revive_dispatch_request,
    stored_dispatch, ReviveDispatchFacts, StoredDispatch,
};
use cma_operation_runner::fenced_timeout::OperationResource;
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};
use mongodb::bson::doc;

#[test]
fn a_boot_has_exactly_32_lowercase_digits() {
    assert!(lower_hex_32("0123456789abcdef".repeat(2).as_bytes()));
    for refused in [
        "f".repeat(31),
        "f".repeat(33),
        "F".repeat(32),
        "g".repeat(32),
        format!("{} ", "f".repeat(31)),
        String::new(),
    ] {
        assert!(!lower_hex_32(refused.as_bytes()), "{refused}");
    }
}

const NEW_BOOT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const STOPPED_BOOT: &str = "cccccccccccccccccccccccccccccccc";
const PAYLOAD: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";

fn sent() -> ReviveDispatchFacts<'static> {
    ReviveDispatchFacts {
        kind: MajorOpKind::ReviveSandbox,
        phase: OpExecPhase::Executing,
        status: SandboxStatus::Reviving,
        operation_sandbox: "sandbox",
        sandbox: "sandbox",
        owner_epoch: 3,
        generation: 7,
        newest_generation: 7,
        runtime: "runtime",
        retained_runtime: Some("runtime"),
        boot: NEW_BOOT,
        stopped_boot: Some(STOPPED_BOOT),
        payload: PAYLOAD,
        home: "home",
        retained_home: Some("home"),
    }
}

#[test]
fn a_batch_goes_only_to_a_new_boot_of_the_retained_runtime() {
    let facts = sent();
    assert!(revive_dispatch_authorized(&facts));
    assert!(revive_dispatch_authorized(&ReviveDispatchFacts {
        stopped_boot: None,
        ..facts
    }));
    let refused = |change: fn(&mut ReviveDispatchFacts<'static>)| {
        let mut changed = facts;
        change(&mut changed);
        !revive_dispatch_authorized(&changed)
    };
    assert!(refused(|facts| facts.kind = MajorOpKind::PauseSandbox));
    assert!(refused(|facts| facts.phase = OpExecPhase::FencingRollback));
    assert!(refused(|facts| facts.status = SandboxStatus::Paused));
    assert!(refused(|facts| facts.operation_sandbox = "other"));
    assert!(refused(|facts| facts.sandbox = "other"));
    assert!(refused(|facts| facts.owner_epoch = 0));
    assert!(refused(|facts| facts.newest_generation = 8));
    assert!(refused(|facts| {
        facts.generation = 0;
        facts.newest_generation = 0;
    }));
    // Another boot than the stopped one, and a payload of the right length, still need their exact form.
    assert!(refused(
        |facts| facts.boot = "GGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGG"
    ));
    assert!(refused(|facts| facts.boot = &NEW_BOOT[1..]));
    assert!(refused(|facts| {
        facts.payload = "GGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGGG"
    }));
    assert!(refused(|facts| facts.payload = &PAYLOAD[1..]));
    assert!(refused(|facts| facts.runtime = "other"));
    assert!(refused(|facts| facts.retained_runtime = None));
    assert!(refused(|facts| facts.boot = STOPPED_BOOT));
    assert!(refused(|facts| facts.home = "other"));
    assert!(refused(|facts| facts.retained_home = None));
}

#[test]
fn a_dispatch_names_one_sandbox_and_generation() {
    let (parent, agent) = (
        OperationResource::Sandbox,
        OperationResource::Agent("agent-a".into()),
    );
    assert!(revive_dispatch_request(
        &parent, "sandbox", "sandbox", "sandbox", 7, 7
    ));
    assert!(!revive_dispatch_request(
        &agent, "sandbox", "sandbox", "sandbox", 7, 7
    ));
    assert!(!revive_dispatch_request(
        &parent, "other", "sandbox", "sandbox", 7, 7
    ));
    assert!(!revive_dispatch_request(
        &parent, "sandbox", "sandbox", "other", 7, 7
    ));
    assert!(!revive_dispatch_request(
        &parent, "sandbox", "sandbox", "sandbox", 7, 8
    ));
}

#[test]
fn one_operation_records_one_dispatch() {
    assert_eq!(stored_dispatch(None), StoredDispatch::Record);
    assert_eq!(stored_dispatch(Some(true)), StoredDispatch::Recorded);
    assert_eq!(stored_dispatch(Some(false)), StoredDispatch::Conflict);
}

#[tokio::test]
async fn only_an_executing_revive_reads_its_dispatch() {
    let store = unreachable_store().await;
    let mut child = revive();
    child.resource = OperationResource::Agent("agent-a".into());
    let mut pause = revive();
    pause.lease.op_kind = MajorOpKind::PauseSandbox;
    let mut fenced = revive();
    fenced.lease.phase = OpExecPhase::FencingRollback;
    for refused in [&child, &pause, &fenced] {
        assert_eq!(
            store.read_revive_receiver_dispatch(&NoRows, refused).await,
            Ok(None)
        );
    }
    assert!(store
        .read_revive_receiver_dispatch(&NoRows, &revive())
        .await
        .is_err());
}

#[test]
fn a_row_needs_both_its_dispatch_and_its_permit() {
    for row in [
        doc! {},
        doc! { "op_revive_dispatch": {} },
        doc! { "op_runtime_transition_permit": {} },
    ] {
        assert_eq!(
            revive_dispatch_from_row(&revive(), &row, |_| panic!("no Sandbox is decoded")),
            Ok(None)
        );
    }
    // Without an operation in flight the stored dispatch cannot be used.
    let row = doc! { "op_revive_dispatch": {}, "op_runtime_transition_permit": {} };
    let mut settled = sandbox();
    settled.hydrate_operation_lease(None);
    assert!(revive_dispatch_from_row(&revive(), &row, |_| Ok(settled.clone())).is_err());
}

#[test]
fn a_dispatch_needs_the_image_of_its_runtime() {
    assert!(dispatch_is_retained(&sent(), Some("image"), "image"));
    for stored in [Some("other"), Some(""), None] {
        assert!(!dispatch_is_retained(&sent(), stored, "image"));
    }
    let fenced = ReviveDispatchFacts {
        phase: OpExecPhase::FencingRollback,
        ..sent()
    };
    assert!(!dispatch_is_retained(&fenced, Some("image"), "image"));
}
