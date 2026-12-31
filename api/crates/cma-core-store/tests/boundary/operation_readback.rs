use cma_core_store::sandbox_storage::operation_readback::rules::{
    admitted_numeric_value, admitted_owner_epoch, held_observation_includes_binding,
    read_admitted_status, AdmittedNumber, AdmittedNumericField,
};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};

#[test]
fn held_observation_only_projects_binding_for_create_and_executing_revive() {
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        assert!(held_observation_includes_binding(
            MajorOpKind::ProvisionSandbox,
            phase
        ));
        assert!(held_observation_includes_binding(
            MajorOpKind::ClaimPreparedSandbox,
            phase
        ));
        assert!(!held_observation_includes_binding(
            MajorOpKind::UpdateSandboxImage,
            phase
        ));
    }
    assert!(held_observation_includes_binding(
        MajorOpKind::ReviveSandbox,
        OpExecPhase::Executing
    ));
    assert!(!held_observation_includes_binding(
        MajorOpKind::ReviveSandbox,
        OpExecPhase::FencingRollback
    ));
}

#[test]
fn admitted_numeric_fields_preserve_only_the_legacy_attempt_default() {
    use AdmittedNumber::{Attempt, Required};
    use AdmittedNumericField::{Integer, Missing, Other};

    assert_eq!(admitted_numeric_value(Missing, Attempt), Some(0));
    assert_eq!(admitted_numeric_value(Missing, Required), None);
    assert_eq!(admitted_numeric_value(Other, Attempt), None);
    assert_eq!(admitted_numeric_value(Integer(-1), Required), None);
    assert_eq!(
        admitted_numeric_value(Integer(4294967295), Attempt),
        Some(4294967295)
    );
    assert_eq!(admitted_numeric_value(Integer(4294967296), Attempt), None);
    assert_eq!(
        admitted_numeric_value(Integer(4294967296), Required),
        Some(4294967296)
    );
}

#[test]
fn admitted_status_preserves_observation_and_decoder_error_order() {
    assert_eq!(
        read_admitted_status(Err("invalid BSON"), || panic!(
            "invalid status cannot resolve a lease status"
        )),
        Err("invalid BSON")
    );
    assert_eq!(
        read_admitted_status(Ok("reviving"), || Err("foreign lease")),
        Err("foreign lease")
    );
    assert_eq!(
        read_admitted_status(Ok("reviving"), || Ok::<_, &str>("pausing")),
        Ok(false)
    );
    assert_eq!(
        read_admitted_status(Ok("reviving"), || Ok::<_, &str>("reviving")),
        Ok(true)
    );
}

#[test]
fn admitted_epoch_chooses_only_the_operation_kinds_own_decoder() {
    assert_eq!(
        admitted_owner_epoch(
            MajorOpKind::ReviveSandbox,
            || Ok::<_, &str>(None),
            || panic!("retained Revive uses the optional decoder")
        ),
        Ok(0)
    );
    assert_eq!(
        admitted_owner_epoch(
            MajorOpKind::UpdateSandboxImage,
            || Ok::<_, &str>(Some(-1)),
            || panic!("image update uses the retained decoder")
        ),
        Ok(u64::MAX)
    );
    assert_eq!(
        admitted_owner_epoch(
            MajorOpKind::PauseSandbox,
            || panic!("Pause uses the required integer"),
            || Ok::<_, &str>(17)
        ),
        Ok(17)
    );
    assert_eq!(
        admitted_owner_epoch(
            MajorOpKind::ReviveSandbox,
            || Err("corrupt stored epoch"),
            || panic!("retained epoch refusal is final")
        ),
        Err("corrupt stored epoch")
    );
}

#[test]
fn admitted_clock_stays_with_the_original_operation() {
    use cma_core_store::sandbox_storage::operation_readback::rules::{
        admitted_shard_matches, read_admitted_with_clock,
    };

    assert!(admitted_shard_matches(7, 7));
    assert!(!admitted_shard_matches(7, 19));
    assert_eq!(
        read_admitted_with_clock(Ok("operation-13"), || Ok::<_, &str>(101)),
        Ok(("operation-13", 101))
    );
    assert_eq!(
        read_admitted_with_clock::<&str, &str>(Err("invalid operation"), || panic!(
            "a corrupt operation cannot read a clock"
        )),
        Err("invalid operation")
    );
    assert_eq!(
        read_admitted_with_clock(Ok("operation-13"), || Err("invalid clock")),
        Err("invalid clock")
    );
}

#[test]
fn admitted_filter_keeps_the_original_custody_and_retry_boundary() {
    use cma_core_store::sandbox_storage::operation_readback::rules::admitted_query;

    let query = admitted_query("sbx_admitted", 65_535);
    assert_eq!(query.id, ("_id", "sbx_admitted"));
    assert_eq!(query.shard, ("shard_id", 65_535));
    assert_eq!(
        query.status,
        (
            "status",
            ["provisioning", "pausing", "reviving", "rotating"]
        )
    );
    assert_eq!(
        query.phase,
        ("op_lease.phase", ["executing", "fencing_rollback"])
    );
    assert_eq!(query.retry, ("op_retry_at_ms", "$op_retry_at_ms", "$lte"));
}

#[tokio::test]
async fn another_shard_is_refused_before_the_read() {
    use layer2_core::{sandbox::SandboxStoreError, SandboxId};

    let store = super::sandbox_records::silent_store().await;
    let id = SandboxId("sbx-admitted".into());
    let shard = layer2_core::sandbox_shard_id(id.as_str());
    let read = async |shard| {
        store
            .read_admitted_sandbox_operation(
                &id,
                shard,
                |_| panic!("no row was read"),
                |_| panic!("no row was read"),
            )
            .await
    };
    assert!(matches!(
        read(shard + 1).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert!(matches!(
        read(shard).await,
        Err(SandboxStoreError::Unavailable(_))
    ));
}

#[test]
fn the_admitted_projection_reads_only_the_context_and_the_clock() {
    use mongodb::bson::doc;

    assert_eq!(
        cma_core_store::sandbox_storage::operation_readback::admitted_projection(),
        doc! {
            "server_now_ms": {"$toLong": "$$NOW"},
            "status": 1, "op_lease": 1, "op_attempt": 1, "owner_epoch": 1,
            "runtime_generation": 1, "op_quiescence_target": 1,
        }
    );
}
