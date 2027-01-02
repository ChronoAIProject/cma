use cma_core_store::sandbox_storage::retirement_inventory::*;
use cma_sandbox_domain::status::SandboxStatus;
use cma_types::operation_keys::CompensationDebtKind;

#[test]
fn keeps_exact_retirement_inventory_and_debt_routes() {
    use CompensationDebtKind::{
        ChannelUnbind, CredentialRevoke, HomeStorageRelease, PoolClaimCleanup,
    };
    assert!(matches!(
        retirement_inventory_read(None::<u64>),
        RetirementInventoryRead::Fetch
    ));
    assert!(matches!(
        retirement_inventory_read(Some(None::<u64>)),
        RetirementInventoryRead::Prefetched(None)
    ));
    assert_eq!(
        retirement_migrated_release(
            Some(true),
            SandboxStatus::Failed,
            RetirementStoredLease::Absent,
            18
        ),
        Some(17)
    );
    assert_eq!(
        retirement_migrated_release(
            Some(true),
            SandboxStatus::Failed,
            RetirementStoredLease::Null,
            18
        ),
        Some(17)
    );
    for (slot, status, lease, fence) in [
        (None, SandboxStatus::Failed, RetirementStoredLease::Null, 18),
        (
            Some(false),
            SandboxStatus::Failed,
            RetirementStoredLease::Null,
            18,
        ),
        (
            Some(true),
            SandboxStatus::Active,
            RetirementStoredLease::Null,
            18,
        ),
        (
            Some(true),
            SandboxStatus::Failed,
            RetirementStoredLease::Present,
            18,
        ),
        (
            Some(true),
            SandboxStatus::Failed,
            RetirementStoredLease::Null,
            0,
        ),
    ] {
        assert_eq!(
            retirement_migrated_release(slot, status, lease, fence),
            None
        );
    }
    let route = |kind, marker, resource, seen, key| {
        retirement_inventory_debt(kind, marker, resource, "sandbox", seen, key)
    };
    assert!(matches!(
        route(CredentialRevoke, true, Some("sandbox"), false, 19),
        RetirementInventoryDebt::PredecessorMint(19)
    ));
    assert!(matches!(
        route(CredentialRevoke, true, Some("sandbox"), true, 23),
        RetirementInventoryDebt::RefuseDuplicateMint
    ));
    assert!(matches!(
        route(CredentialRevoke, true, Some("foreign"), false, 29),
        RetirementInventoryDebt::Credential(29)
    ));
    assert!(matches!(
        route(CredentialRevoke, false, Some("sandbox"), true, 31),
        RetirementInventoryDebt::Credential(31)
    ));
    assert!(matches!(
        route(ChannelUnbind, true, Some("sandbox"), true, 37),
        RetirementInventoryDebt::Channel(37)
    ));
    assert!(matches!(
        route(HomeStorageRelease, true, Some("sandbox"), true, 41),
        RetirementInventoryDebt::Home(41)
    ));
    assert!(matches!(
        route(PoolClaimCleanup, true, Some("sandbox"), true, 43),
        RetirementInventoryDebt::Pool(43)
    ));
    assert!(matches!(
        retirement_pool_guard(Some(7), 11),
        RetirementPoolGuard::Prefetch {
            prefetch: 7,
            key: 11
        }
    ));
    assert!(matches!(
        retirement_pool_guard(None::<u64>, 11),
        RetirementPoolGuard::Inventory(11)
    ));
    assert_eq!(retirement_adopted_claim(None, 53), Some(53));
    assert_eq!(retirement_adopted_claim(Some(57), 53), None);
    assert!(!retirement_issuance_accounted(false, false, false));
    assert!(retirement_issuance_accounted(true, false, false));
    assert!(retirement_issuance_accounted(false, true, false));
    assert!(retirement_issuance_accounted(false, false, true));
}

#[test]
fn keeps_original_retirement_credential_custody() {
    let exact = || RetirementIssuanceScope {
        owner: "owner",
        sandbox: "sandbox",
        expected_owner: "owner",
        expected_sandbox: "sandbox",
        managed: true,
    };
    assert!(matches!(
        retirement_inventory_issuance(exact(), Some(19), false),
        RetirementInventoryIssuance::Prepared(19)
    ));
    assert!(matches!(
        retirement_inventory_issuance(exact(), None::<u64>, true),
        RetirementInventoryIssuance::CoveredLegacy
    ));
    assert!(matches!(
        retirement_inventory_issuance(exact(), None::<u64>, false),
        RetirementInventoryIssuance::MissingMigrationDebt
    ));
    for foreign in [
        RetirementIssuanceScope {
            owner: "foreign",
            ..exact()
        },
        RetirementIssuanceScope {
            sandbox: "foreign",
            ..exact()
        },
        RetirementIssuanceScope {
            managed: false,
            ..exact()
        },
    ] {
        assert!(matches!(
            retirement_inventory_issuance(foreign, Some(19), true),
            RetirementInventoryIssuance::ForeignCustody
        ));
    }
    assert!(matches!(
        retirement_inventory_key(Some(17), 2, Some((17, 19))),
        RetirementInventoryKey::Bind(19)
    ));
    assert!(matches!(
        retirement_inventory_key(Some(13), 2, Some((17, 19))),
        RetirementInventoryKey::ReadHistory
    ));
    assert!(matches!(
        retirement_inventory_key(None, 1, Some((17, 19))),
        RetirementInventoryKey::SkipDuplicate
    ));
    assert!(matches!(
        retirement_inventory_key(None, 2, Some((17, 19))),
        RetirementInventoryKey::ReadHistory
    ));
    assert!(retirement_material_checks_connection(Some(17), 17));
    assert!(!retirement_material_checks_connection(Some(17), 19));
    assert!(!retirement_material_checks_connection(None, 19));
    assert_eq!(retirement_material_connection(false, Some(23)), Err(()));
    assert_eq!(retirement_material_connection(true, Some(23)), Ok(Some(23)));
    assert_eq!(retirement_material_connection(true, None::<u64>), Ok(None));
    let original = || RetirementOriginalCredential {
        issuance: Some((&29, "original", "digest")),
        issuer: "issuer",
        connection: Some("original-connection"),
        grant: Some(31),
    };
    let minted = retirement_credential_binding(
        RetirementCredentialTarget::Mint {
            operation: "original",
            issuer: "issuer",
            digest: "digest",
        },
        original(),
    );
    assert_eq!(
        (minted.issuance, minted.connection, minted.grant),
        (Some(&29), Some("original-connection"), Some(31))
    );
    let exact = retirement_credential_binding(
        RetirementCredentialTarget::Key {
            issued: true,
            connection: Some("key-connection"),
        },
        original(),
    );
    assert_eq!(
        (exact.issuance, exact.connection, exact.grant),
        (Some(&29), Some("key-connection"), Some(31))
    );
    let fallback = retirement_credential_binding(
        RetirementCredentialTarget::Key {
            issued: true,
            connection: None,
        },
        original(),
    );
    assert_eq!(fallback.connection, Some("original-connection"));
    for wrong in [
        RetirementCredentialTarget::Mint {
            operation: "wrong",
            issuer: "issuer",
            digest: "digest",
        },
        RetirementCredentialTarget::Mint {
            operation: "original",
            issuer: "wrong",
            digest: "digest",
        },
        RetirementCredentialTarget::Mint {
            operation: "original",
            issuer: "issuer",
            digest: "wrong",
        },
        RetirementCredentialTarget::Key {
            issued: false,
            connection: Some("key-connection"),
        },
    ] {
        let rejected = retirement_credential_binding(wrong, original());
        assert_eq!(
            (rejected.issuance, rejected.connection, rejected.grant),
            (None, None, None)
        );
    }
}

#[test]
fn keeps_exact_retirement_debt_plan_and_pending_fallback() {
    use cma_core_store::sandbox_storage::retirement_parent_custody::rules::RetirementDebtReference;
    assert_eq!(retirement_nonempty_targets(&[13, 17]), Some([13, 17].as_slice()));
    assert_eq!(retirement_nonempty_targets(&[] as &[u64]), None);
    let first = RetirementDebtReference {
        key: "same-key", kind: CompensationDebtKind::CredentialRevoke, origin_fence: 17,
    };
    let other_fence = RetirementDebtReference { origin_fence: 19, ..first };
    let other_kind = RetirementDebtReference { kind: CompensationDebtKind::ChannelUnbind, ..first };
    let retained = retirement_debt_dedup(&[first, first, other_fence, other_kind, first]);
    assert_eq!(retained, [true, false, true, true, true]);

    assert_eq!(
        retirement_debt_plan_inputs(Some(13), Some(17)),
        Some((13, 17))
    );
    assert_eq!(retirement_debt_plan_inputs(Some(13), None::<u64>), None);
    assert_eq!(retirement_debt_plan_inputs(None::<u64>, Some(17)), None);
    let targets = [19, 23];
    assert!(matches!(
        retirement_credential_debt(Some(29), &targets),
        RetirementCredentialDebt::Transfer {
            guard: 29,
            targets: [19, 23]
        }
    ));
    assert!(matches!(
        retirement_credential_debt(Some(29), &[] as &[u64]),
        RetirementCredentialDebt::Transfer {
            guard: 29,
            targets: []
        }
    ));
    assert!(matches!(
        retirement_credential_debt(None::<u64>, &targets),
        RetirementCredentialDebt::New([19, 23])
    ));
    assert!(matches!(
        retirement_credential_debt(None::<u64>, &[] as &[u64]),
        RetirementCredentialDebt::None
    ));
    assert!(matches!(
        retirement_debt_group(Some(31), 0),
        RetirementDebtGroup::Write(31)
    ));
    assert!(matches!(
        retirement_debt_group(None::<u64>, 1),
        RetirementDebtGroup::Existing
    ));
    assert!(matches!(
        retirement_debt_group(None::<u64>, 0),
        RetirementDebtGroup::NoEffect
    ));
    assert!(retirement_debt_key_present(
        &["first", "second", "exact"],
        "exact"
    ));
    assert!(!retirement_debt_key_present(
        &["first", "second", "foreign"],
        "exact"
    ));
    assert!(retirement_seals_credential(
        false,
        &["foreign", "exact"],
        "exact"
    ));
    assert!(!retirement_seals_credential(
        true,
        &["foreign", "exact"],
        "exact"
    ));
    assert!(!retirement_seals_credential(false, &["foreign"], "exact"));
}
