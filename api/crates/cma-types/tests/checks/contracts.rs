use crate::error;
use cma_types::{admission::CapacityKind, *};
use std::time::UNIX_EPOCH;

#[test]
fn capacity_and_core_errors() {
    use CapacityKind::*;
    use CoreError::*;
    for (kind, debug, const_code, const_guidance, code, msg, help) in [
        (
            Registrations,
            "Registrations",
            const { Registrations.code() },
            const { Registrations.guidance() },
            "registration_closed",
            "registration capacity is unavailable",
            "New sign-ups are temporarily closed. Existing accounts are unaffected.",
        ),
        (
            RetainedHomes,
            "RetainedHomes",
            const { RetainedHomes.code() },
            const { RetainedHomes.guidance() },
            "sandbox_capacity_unavailable",
            "retained home capacity is unavailable",
            "Sandbox capacity is temporarily unavailable. Retry later.",
        ),
        (
            ActiveSessions,
            "ActiveSessions",
            const { ActiveSessions.code() },
            const { ActiveSessions.guidance() },
            "session_capacity_unavailable",
            "active session capacity is unavailable",
            "Active session capacity is temporarily unavailable. Retry later.",
        ),
    ] {
        error(kind, msg, debug);
        assert_eq!(const_code, code);
        assert_eq!(const_guidance, help);
        assert_eq!(kind.code(), code);
        assert_eq!(kind.guidance(), help);
        let wrapped = AdmissionCapacity(kind);
        assert_eq!(wrapped.code(), code);
        error(
            wrapped,
            &format!("admission capacity is unavailable: {msg}"),
            &format!("AdmissionCapacity({debug})"),
        );
    }
    for (err, debug, code, message) in [
        (
            AdmissionCeilingsWritesUnavailable,
            "AdmissionCeilingsWritesUnavailable",
            "admission_ceilings_writes_unavailable",
            "saving admission ceilings is not available yet",
        ),
        (
            AdmissionPaused,
            "AdmissionPaused",
            "admission_paused",
            "new work is temporarily paused; existing work continues",
        ),
        (
            AdmissionControlWritesUnavailable,
            "AdmissionControlWritesUnavailable",
            "admission_control_writes_unavailable",
            "saving admission control is not available yet",
        ),
        (
            ModelBudgetWritesUnavailable,
            "ModelBudgetWritesUnavailable",
            "model_budget_writes_unavailable",
            "saving model budget settings is not available yet",
        ),
        (Forbidden, "Forbidden", "forbidden", "forbidden"),
        (
            InvalidRequest("x".into()),
            r#"InvalidRequest("x")"#,
            "invalid_request",
            "invalid request: x",
        ),
        (
            InvalidState("x".into()),
            r#"InvalidState("x")"#,
            "invalid_state",
            "invalid state for operation: x",
        ),
        (
            RuntimeUnavailable("x".into()),
            r#"RuntimeUnavailable("x")"#,
            "runtime_unavailable",
            "runtime unavailable: x",
        ),
        (
            RuntimeRefused("x".into()),
            r#"RuntimeRefused("x")"#,
            "runtime_refused",
            "runtime refused: x",
        ),
        (
            ServiceNotGranted("x".into()),
            r#"ServiceNotGranted("x")"#,
            "service_not_granted",
            "service not granted: x",
        ),
        (
            ServiceCatalogUnavailable("x".into()),
            r#"ServiceCatalogUnavailable("x")"#,
            "service_catalogue_unavailable",
            "service catalogue unavailable: x",
        ),
        (
            SkillCatalogUnavailable("x".into()),
            r#"SkillCatalogUnavailable("x")"#,
            "skill_catalogue_unavailable",
            "skill catalogue unavailable: x",
        ),
    ] {
        assert_eq!(err.code(), code);
        error(err, message, debug);
    }
}

#[test]
fn public_paths_name_the_same_items() {
    use cma_types::{
        activity, activity_detail, authz, clock, directory, error, ids, operation, operation_keys,
        paging, pressure, pressure_service,
    };
    macro_rules! aliases {
        ($module:ident, $($name:ident),+) => {$(
            assert_eq!(std::any::TypeId::of::<$module::$name>(),std::any::TypeId::of::<cma_types::$name>());
        )+};
    }
    aliases!(
        activity,
        ActivityAction,
        ActivityChannel,
        ActivityId,
        ActivityOutcome,
        ActivityQuery,
        ActivityResult,
        ActivitySummary,
        ActivityTarget
    );
    aliases!(activity_detail, ActivityDetail, DetailKey);
    aliases!(authz, Authorization, Caller, Capability);
    aliases!(directory, DirectoryQuery, PublicIdentity, RegisteredUser);
    aliases!(error, CoreError);
    aliases!(
        ids,
        AgentId,
        AgentProfileId,
        LaunchId,
        SandboxId,
        SandboxProfileId,
        ServiceHandoffId,
        ServiceId,
        SkillId,
        SubjectId,
        WorkspaceId,
        WorkspaceProfileId,
        WorktreeId
    );
    aliases!(operation, OperationClaim, OperationReservation, StoreError);
    aliases!(
        operation_keys,
        CompensationDebtKind,
        DerivedOpKey,
        DeterministicKeyTree,
        OutboxStatus
    );
    aliases!(paging, PageRequest);
    assert_eq!(
        std::any::TypeId::of::<paging::Page<()>>(),
        std::any::TypeId::of::<Page<()>>()
    );
    aliases!(
        pressure,
        CpuPressure,
        CpuPressurePolicy,
        CpuPressureSample,
        CpuPressureTransition,
        InvalidPressurePolicy,
        MemoryPressure,
        MemoryPressurePolicy,
        PressureSample,
        PressureTransition
    );
    aliases!(pressure_service, PressureEdges, PressureMonitor);
    assert_eq!(activity::DEFAULT_ACTIVITY_LIMIT, DEFAULT_ACTIVITY_LIMIT);
    assert_eq!(activity::MAX_ACTIVITY_LIMIT, MAX_ACTIVITY_LIMIT);
    assert_eq!(
        activity::ACTIVITY_OUTCOME_UNCONFIRMED,
        ACTIVITY_OUTCOME_UNCONFIRMED
    );
    assert_eq!(
        ids::DELETED_ACCOUNT_SUBJECT,
        cma_types::DELETED_ACCOUNT_SUBJECT
    );
    assert_eq!(paging::DEFAULT_PAGE_SIZE, DEFAULT_PAGE_SIZE);
    assert_eq!(paging::MAX_PAGE_SIZE, MAX_PAGE_SIZE);
    assert_eq!(operation_keys::SHARD_BUCKET_COUNT, SHARD_BUCKET_COUNT);
    fn same<T>(_: T, _: T) {}
    same(clock::rfc3339_at, rfc3339_at);
    same(clock::seconds_from_rfc3339, seconds_from_rfc3339);
    same(operation_keys::sandbox_shard_id, sandbox_shard_id);
    same(operation_keys::pool_shard_id, pool_shard_id);
    same(
        operation_keys::ingress_payload_digest,
        ingress_payload_digest,
    );
    assert_eq!(clock::rfc3339_at(UNIX_EPOCH), rfc3339_at(UNIX_EPOCH));
    assert_eq!(clock::seconds_from_rfc3339(""), seconds_from_rfc3339(""));
    assert_eq!(operation_keys::sandbox_shard_id("a"), sandbox_shard_id("a"));
    assert_eq!(operation_keys::pool_shard_id("a"), pool_shard_id("a"));
    assert_eq!(
        operation_keys::ingress_payload_digest(b"x"),
        ingress_payload_digest(b"x")
    );
}

#[test]
fn public_trait_bounds() {
    use cma_types::resource_access::*;
    fn eq<T: Eq>() {}
    fn copy<T: Copy>() {}
    eq::<Caller>();
    eq::<DetailKey>();
    eq::<OperationClaim>();
    eq::<OperationReservation>();
    eq::<DerivedOpKey>();
    eq::<DeterministicKeyTree>();
    eq::<PressureEdges>();
    eq::<CredentialContext>();
    eq::<CredentialSource>();
    eq::<ResourceScope>();
    copy::<AccessPurpose>();
    copy::<SharingIsolation>();
    copy::<CapacityKind>();
    copy::<MemoryPressurePolicy>();
    copy::<InvalidPressurePolicy>();
    copy::<CredentialSource>();
}

#[test]
fn caller_and_grant_equality() {
    use Capability::*;
    let grants = || Authorization::new([UseOwnSandboxes, CreateSandbox]);
    crate::distinct(|| {
        [
            grants(),
            Authorization::none(),
            Authorization::new([CreateSandbox]),
            Authorization::new([UseOwnSandboxes]),
        ]
    });
    let caller = || Caller::new(SubjectId::new("s"), grants());
    crate::distinct(|| {
        [
            caller(),
            Caller::new(SubjectId::new("t"), grants()),
            Caller::new(SubjectId::new("s"), Authorization::none()),
        ]
    });
    assert_eq!(
        format!("{:?}", grants()),
        "Authorization({CreateSandbox, UseOwnSandboxes})"
    );
    assert_eq!(
        format!("{:?}", caller()),
        r#"Caller { subject: SubjectId("s"), authorization: Authorization({CreateSandbox, UseOwnSandboxes}) }"#
    );
}

#[test]
fn refusal_payloads_and_variants() {
    use cma_types::InvalidPressurePolicy as Policy;
    use CapacityKind::*;
    use CoreError::*;
    crate::distinct(|| [Registrations, RetainedHomes, ActiveSessions]);
    assert_eq!(
        format!("{:?}", InvalidRequest("bad".into())),
        r#"InvalidRequest("bad")"#
    );
    crate::distinct(|| {
        [
            AdmissionCapacity(Registrations),
            AdmissionCapacity(RetainedHomes),
            AdmissionCapacity(ActiveSessions),
            AdmissionCeilingsWritesUnavailable,
            AdmissionPaused,
            AdmissionControlWritesUnavailable,
            ModelBudgetWritesUnavailable,
            Forbidden,
            InvalidRequest("x".into()),
            InvalidRequest("y".into()),
            InvalidState("x".into()),
            InvalidState("y".into()),
            RuntimeRefused("x".into()),
            RuntimeRefused("y".into()),
            RuntimeUnavailable("x".into()),
            RuntimeUnavailable("y".into()),
            ServiceNotGranted("x".into()),
            ServiceNotGranted("y".into()),
            ServiceCatalogUnavailable("x".into()),
            ServiceCatalogUnavailable("y".into()),
            SkillCatalogUnavailable("x".into()),
            SkillCatalogUnavailable("y".into()),
            InvalidPressurePolicy(Policy::EntryIsACrossing { got: 0 }),
            InvalidPressurePolicy(Policy::EntryIsACrossing { got: 1 }),
        ]
    });
    use Policy::*;
    let band = |enter, exit, width, min| BandTooNarrow {
        enter,
        exit,
        width,
        min,
    };
    crate::distinct(|| {
        [
            ThresholdOutOfRange { got: 0 },
            ThresholdOutOfRange { got: 1001 },
            EntryIsACrossing { got: 0 },
            EntryIsACrossing { got: 1 },
            band(8, 3, 5, 50),
            band(9, 3, 5, 50),
            band(8, 4, 5, 50),
            band(8, 3, 6, 50),
            band(8, 3, 5, 51),
            LeavingIsEasierThanEntering { enter: 4, exit: 1 },
            LeavingIsEasierThanEntering { enter: 4, exit: 2 },
            LeavingIsEasierThanEntering { enter: 3, exit: 1 },
            SettleTooShort { got: 59, min: 60 },
            SettleTooShort { got: 58, min: 60 },
            SettleTooShort { got: 59, min: 61 },
        ]
    });
}
