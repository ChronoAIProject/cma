use cma_core_store::sandbox_transactions::launch_repair_readback::{
    launch_repair_epoch,
    rules::{launch_lineage, LaunchLineage},
};
use layer2_core::sandbox::SandboxStoreError;
use mongodb::bson::Bson;

#[test]
fn epoch_errors_distinguish_missing_invalid_and_exhausted() {
    assert_eq!(launch_repair_epoch(None, false).unwrap(), 1);
    for field in [
        None,
        Some(Bson::Null),
        Some(Bson::Int32(0)),
        Some(Bson::Int64(-1)),
    ] {
        assert!(matches!(
            launch_repair_epoch(field.as_ref(), true),
            Err(SandboxStoreError::Corrupt(message)) if message == "invalid Sandbox receiver epoch"
        ));
    }
    assert_eq!(launch_repair_epoch(Some(&Bson::Int32(7)), true).unwrap(), 8);
    assert_eq!(
        launch_repair_epoch(Some(&Bson::Int64(7)), false).unwrap(),
        8
    );
    assert!(matches!(
        launch_repair_epoch(Some(&Bson::Int64(i64::MAX)), false),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn workspace_pin_requires_matching_lineage() {
    let original = ("create:sbx", 1);
    let later = ("repair:sbx", 5);
    assert!(matches!(
        launch_lineage(original, None, Some(original)),
        LaunchLineage::Reconstruct
    ));
    assert!(matches!(
        launch_lineage(original, None, Some(later)),
        LaunchLineage::StoredPinOnly
    ));
    assert!(matches!(
        launch_lineage(original, Some(original), Some(later)),
        LaunchLineage::Reconstruct
    ));
    assert!(matches!(
        launch_lineage(original, Some(("create:sbx", 2)), Some(later)),
        LaunchLineage::Refused
    ));
    assert!(matches!(
        launch_lineage(original, Some(original), None),
        LaunchLineage::Refused
    ));
}

#[test]
fn provider_custody_keeps_exact_generation_claim_and_controller() {
    use cma_core_store::sandbox_transactions::launch_repair_readback::provider_rules::{
        launch_claim_identity, launch_controller_identity, LaunchClaimIdentity,
    };

    let claim = || LaunchClaimIdentity {
        name: "claim-a",
        uid: "u",
        sandbox: Some("sbx"),
    };
    let foreign = LaunchClaimIdentity {
        name: "claim-b",
        ..claim()
    };
    assert!(launch_claim_identity(Some(7), 7, &claim(), &claim(), "v"));
    assert!(!launch_claim_identity(Some(6), 7, &claim(), &claim(), "v"));
    assert!(!launch_claim_identity(Some(7), 7, &claim(), &foreign, "v"));
    assert!(!launch_claim_identity(
        Some(7),
        7,
        &claim(),
        &claim(),
        "\u{2003} \t"
    ));
    let before = Some(("u", "v"));
    assert!(launch_controller_identity(
        "alloc-a",
        "alloc-a",
        before,
        before,
        Some(("c", "v"))
    ));
    assert!(!launch_controller_identity(
        "alloc-a",
        "alloc-b",
        before,
        before,
        Some(("c", "v"))
    ));
    assert!(!launch_controller_identity(
        "alloc-a", "alloc-a", None, before, None
    ));
    assert!(!launch_controller_identity(
        "alloc-a",
        "alloc-a",
        before,
        None,
        Some(("", "v"))
    ));
}

#[test]
fn workspace_pins_preserve_id_index_and_count() {
    use cma_core_store::sandbox_transactions::launch_repair_readback::rules::{
        launch_workspace_count_matches, launch_workspace_pin_matches,
    };

    assert!(launch_workspace_pin_matches((2, "new"), 2, "new", "old"));
    assert!(launch_workspace_pin_matches((2, "old"), 2, "new", "old"));
    assert!(!launch_workspace_pin_matches(
        (2, "foreign"),
        2,
        "new",
        "old"
    ));
    assert!(!launch_workspace_pin_matches((1, "new"), 2, "new", "old"));
    assert!(launch_workspace_count_matches(None, 2));
    assert!(launch_workspace_count_matches(Some(2), 2));
    assert!(!launch_workspace_count_matches(Some(1), 2));
    assert!(!launch_workspace_count_matches(Some(3), 2));
}

#[test]
fn default_workspace_uses_the_exact_pin_source() {
    use cma_core_store::sandbox_transactions::launch_repair_readback::rules::{
        launch_default_pin, launch_workspace_action, LaunchPinSource, LaunchWorkspaceAction,
    };

    assert!(matches!(
        launch_workspace_action(0),
        LaunchWorkspaceAction::Default
    ));
    assert!(matches!(
        launch_workspace_action(4),
        LaunchWorkspaceAction::Profile(4)
    ));
    assert!(matches!(
        launch_default_pin(LaunchLineage::Reconstruct, Some(&9), Some(&17)),
        LaunchPinSource::Stored(&9)
    ));
    assert!(matches!(
        launch_default_pin::<u64, u64>(LaunchLineage::Reconstruct, None, Some(&17)),
        LaunchPinSource::Reconstruct(&17)
    ));
    assert!(matches!(
        launch_default_pin::<u64, u64>(LaunchLineage::StoredPinOnly, None, Some(&17)),
        LaunchPinSource::Refused
    ));
    assert!(matches!(
        launch_default_pin(LaunchLineage::Refused, Some(&9), Some(&17)),
        LaunchPinSource::Refused
    ));
}

#[test]
fn a_saved_workspace_keeps_its_id_only_under_the_same_keys() {
    use cma_core_store::sandbox_transactions::launch_repair_readback::rules::{
        launch_reservation, LaunchReservation,
    };

    for same_keys in [true, false] {
        assert!(matches!(
            launch_reservation(None, same_keys),
            LaunchReservation::Reserve
        ));
        assert!(matches!(
            launch_reservation(Some(false), same_keys),
            LaunchReservation::Refused
        ));
    }
    assert!(matches!(
        launch_reservation(Some(true), true),
        LaunchReservation::Retain
    ));
    assert!(matches!(
        launch_reservation(Some(true), false),
        LaunchReservation::Renumber
    ));
}

#[test]
fn the_occupied_row_check_names_every_possible_workspace() {
    use cma_core_store::sandbox_transactions::launch_repair_readback::rules::{
        launch_reserved_ids, launch_reserved_indices, LaunchReservedIds,
    };

    let item = |index, reserved| LaunchReservedIds {
        index,
        reserved,
        prior: "prior",
        prior_historical: "prior-old",
        original: "original",
        original_historical: "original-old",
    };
    let default = ["pin", "default", "default-old"];
    assert_eq!(launch_reserved_ids(default, &[]), default);
    assert_eq!(launch_reserved_indices(&[]), [0]);
    let items = [item(1, "one"), item(2, "two")];
    assert_eq!(
        launch_reserved_ids(default, &items),
        [
            "pin",
            "default",
            "default-old",
            "one",
            "prior",
            "prior-old",
            "original",
            "original-old",
            "two",
            "prior",
            "prior-old",
            "original",
            "original-old",
        ]
    );
    assert_eq!(launch_reserved_indices(&items), [1, 2, 0]);
    assert_eq!(launch_reserved_indices(&[item(u16::MAX, "x")]), [65_535, 0]);
}

#[test]
fn native_authority_and_claim_belong_together() {
    use cma_core_store::sandbox_transactions::launch_repair_readback::provider_rules::{
        launch_authority, LaunchAuthority,
    };

    assert!(matches!(
        launch_authority(None::<u8>, false, None::<u8>),
        LaunchAuthority::Unclaimed
    ));
    assert!(matches!(
        launch_authority(None::<u8>, false, Some(9)),
        LaunchAuthority::Unclaimed
    ));
    assert!(matches!(
        launch_authority(Some(4), true, Some(9)),
        LaunchAuthority::Claimed(4, 9)
    ));
    assert!(matches!(
        launch_authority(Some(4), false, Some(9)),
        LaunchAuthority::Claimed(4, 9)
    ));
    for native_pool in [true, false] {
        assert!(matches!(
            launch_authority(Some(4), native_pool, None::<u8>),
            LaunchAuthority::Refused
        ));
    }
    assert!(matches!(
        launch_authority(None::<u8>, true, Some(9)),
        LaunchAuthority::Refused
    ));
}

#[test]
fn a_controller_needs_a_target_under_the_same_custody() {
    use cma_core_store::sandbox_transactions::launch_repair_readback::provider_rules::{
        launch_controller, LaunchController, LaunchPreviousTarget,
    };

    for (previous, controller) in [
        (LaunchPreviousTarget::Absent, LaunchController::Unset),
        (LaunchPreviousTarget::Malformed, LaunchController::Corrupt),
        (LaunchPreviousTarget::Foreign, LaunchController::Refused),
        (
            LaunchPreviousTarget::Allocation { same_custody: true },
            LaunchController::Retained,
        ),
        (
            LaunchPreviousTarget::Allocation {
                same_custody: false,
            },
            LaunchController::Refused,
        ),
    ] {
        assert_eq!(launch_controller(previous), controller);
    }
}

#[tokio::test]
async fn a_launch_reserves_nothing_before_its_reads_are_answered() {
    use super::retained_decisions::sandbox;
    use super::retained_revive_readback::unreachable_session;
    use cma_core_store::sandbox_transactions::launch_repair_readback::qualify_launch_workspace;
    use cma_core_store::sandbox_transactions::ApplyError;
    use futures_util::future::BoxFuture;
    use layer2_core::profiles::{
        WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileRef, WorkspaceProfileSnapshot,
    };
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::WorkspaceProfileId;
    use mongodb::bson::{doc, Document};
    use mongodb::ClientSession;

    type Profile<'a> = BoxFuture<'a, Result<WorkspaceProfileSnapshot, ApplyError>>;
    type ReadProfile =
        for<'a> fn(&'a (), &'a mut ClientSession, &'a WorkspaceProfileRef) -> Profile<'a>;
    fn unread<'a>(_: &'a (), _: &'a mut ClientSession, _: &'a WorkspaceProfileRef) -> Profile<'a> {
        panic!("no profile is read")
    }
    fn failed<'a>(_: &'a (), _: &'a mut ClientSession, _: &'a WorkspaceProfileRef) -> Profile<'a> {
        Box::pin(async {
            Err(ApplyError::Driver(mongodb::error::Error::custom(
                "no reply",
            )))
        })
    }
    fn found<'a>(_: &'a (), _: &'a mut ClientSession, _: &'a WorkspaceProfileRef) -> Profile<'a> {
        Box::pin(async {
            Ok(WorkspaceProfileSnapshot {
                id: WorkspaceProfileId("wkp_first".into()),
                revision: 2,
                digest: "b".repeat(64),
                content: WorkspaceProfileContent {
                    location: WorkspaceLocation::Directory {
                        name: "first".into(),
                    },
                    name: "first".into(),
                    setup_commands: vec![],
                    agent_profiles: vec![],
                },
            })
        })
    }

    let (database, _, mut session) = unreachable_session().await;
    let mut current = sandbox();
    current.profile.content.workspace_profiles = vec![WorkspaceProfileRef::new(
        WorkspaceProfileId("wkp_first".into()),
        2,
    )];
    let create = |predecessor: Option<&ActiveOpLease>| {
        ActiveOpLease::successor(
            predecessor,
            format!("create:{}", current.id),
            MajorOpKind::ProvisionSandbox,
            "member-a".into(),
            0,
        )
        .unwrap()
    };
    let first = create(None);
    let mut unleased = current.clone();
    unleased.hydrate_operation_lease(None);
    let mut original = current.clone();
    original.hydrate_operation_lease(Some(first));

    let mut fields = Document::new();
    let workspaces = database.collection("workspaces");
    // The successor needs its operation, and a missing pin needs the original one.
    for (before, next) in [(&original, &unleased), (&unleased, &original)] {
        let refused = qualify_launch_workspace(
            &(),
            &workspaces,
            &mut session,
            &doc! {},
            before,
            next,
            &mut fields,
            unread,
            |_, _| panic!("no profile is compared"),
        )
        .await;
        assert!(matches!(
            refused,
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        ));
    }
    for (read, valid, driver) in [
        (failed as ReadProfile, true, true),
        (found, false, false),
        // Only the check for occupied rows is left, and it reads the database.
        (found, true, true),
    ] {
        let result = qualify_launch_workspace(
            &(),
            &workspaces,
            &mut session,
            &doc! {},
            &original,
            &original,
            &mut fields,
            read,
            if valid { |_, _| true } else { |_, _| false },
        )
        .await;
        match result {
            Err(ApplyError::Driver(_)) => assert!(driver),
            Err(ApplyError::Domain(SandboxStoreError::Conflict)) => assert!(!driver),
            _ => panic!("nothing can be reserved"),
        }
    }
    assert!(fields.is_empty());
}

#[test]
fn a_workspace_is_reserved_under_its_key_and_profile() {
    use cma_core_store::sandbox_transactions::launch_repair_readback::rules::{
        launch_key_source, launch_profile_admitted, launch_reservation_free, LaunchKeySource,
    };
    assert_eq!(
        launch_key_source(Some("lease")),
        LaunchKeySource::Predecessor("lease")
    );
    assert_eq!(launch_key_source(None::<&str>), LaunchKeySource::Original);
    assert!(launch_profile_admitted(true, 1, 1, |l, r| l == r));
    assert!(!launch_profile_admitted(true, 1, 2, |l, r| l == r));
    // The profile of a foreign key is not judged.
    assert!(!launch_profile_admitted(false, 1, 1, |_, _| unreachable!()));
    assert!(launch_reservation_free(None::<&str>));
    assert!(!launch_reservation_free(Some("row")));
}

#[test]
fn a_claim_needs_its_request_and_its_identity() {
    use cma_core_store::sandbox_transactions::launch_repair_readback::provider_rules::{
        launch_claim_retained, LaunchClaimIdentity,
    };

    let claim = |name| LaunchClaimIdentity {
        name,
        uid: "u",
        sandbox: Some("sbx"),
    };
    let retained = |request: u8, generation, name| {
        launch_claim_retained(
            (&request, &1),
            |left, right| left == right,
            generation,
            7,
            &claim(name),
            &claim("claim-a"),
            "v",
        )
    };
    assert!(retained(1, Some(7), "claim-a"));
    assert!(!retained(2, Some(7), "claim-a"));
    assert!(!retained(1, Some(6), "claim-a"));
    assert!(!retained(1, None, "claim-a"));
    assert!(!retained(1, Some(7), "claim-b"));
}
