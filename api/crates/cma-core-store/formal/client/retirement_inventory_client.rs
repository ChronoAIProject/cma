use cma_core_store::sandbox_storage::retirement_inventory::*;
use cma_core_store::sandbox_storage::retirement_parent_custody::rules::RetirementDebtReference;
use cma_sandbox_domain::status::SandboxStatus;
use cma_types::operation_keys::CompensationDebtKind;
use vstd::prelude::*;

verus! {
    pub fn check_retirement_inventory_read() {
        let empty = retirement_inventory_read(Some(None::<u64>));
        assert(empty matches RetirementInventoryRead::Prefetched(observed) && observed is None); // checks retirement_inventory_read_rule as retirement_inventory_read with retirement_inventory_client::check_retirement_inventory_read in retirement_inventory::keeps_exact_retirement_inventory_and_debt_routes
        let missing = retirement_inventory_read(None::<u64>);
        assert(missing is Fetch);
    }

    pub fn check_retirement_migrated_release() {
        let active = retirement_migrated_release(Some(true), SandboxStatus::Active, RetirementStoredLease::Null, 18);
        assert(active is None); // checks retirement_migrated_release_rule as retirement_migrated_release with retirement_inventory_client::check_retirement_migrated_release in retirement_inventory::keeps_exact_retirement_inventory_and_debt_routes
        let absent = retirement_migrated_release(Some(true), SandboxStatus::Failed, RetirementStoredLease::Absent, 18);
        let null = retirement_migrated_release(Some(true), SandboxStatus::Failed, RetirementStoredLease::Null, 18);
        let leased = retirement_migrated_release(Some(true), SandboxStatus::Failed, RetirementStoredLease::Present, 18);
        let occupied = retirement_migrated_release(Some(false), SandboxStatus::Failed, RetirementStoredLease::Null, 18);
        let zero = retirement_migrated_release(Some(true), SandboxStatus::Failed, RetirementStoredLease::Null, 0);
        assert(absent == Some(17) && null == Some(17) && leased is None && occupied is None && zero is None);
    }

    pub fn check_retirement_inventory_debt() {
        proof { reveal_strlit("sandbox"); reveal_strlit("foreign"); }
        let mint = retirement_inventory_debt(CompensationDebtKind::CredentialRevoke, true, Some("sandbox"), "sandbox", false, 19u64);
        assert(mint matches RetirementInventoryDebt::PredecessorMint(debt) && debt == 19); // checks retirement_inventory_debt_rule as retirement_inventory_debt with retirement_inventory_client::check_retirement_inventory_debt in retirement_inventory::keeps_exact_retirement_inventory_and_debt_routes
        let duplicate = retirement_inventory_debt(CompensationDebtKind::CredentialRevoke, true, Some("sandbox"), "sandbox", true, 23u64);
        let foreign = retirement_inventory_debt(CompensationDebtKind::CredentialRevoke, true, Some("foreign"), "sandbox", true, 29u64);
        let ordinary = retirement_inventory_debt(CompensationDebtKind::CredentialRevoke, false, Some("sandbox"), "sandbox", true, 31u64);
        let channel = retirement_inventory_debt(CompensationDebtKind::ChannelUnbind, true, Some("sandbox"), "sandbox", true, 37u64);
        let home = retirement_inventory_debt(CompensationDebtKind::HomeStorageRelease, true, Some("sandbox"), "sandbox", true, 41u64);
        let pool = retirement_inventory_debt(CompensationDebtKind::PoolClaimCleanup, true, Some("sandbox"), "sandbox", true, 43u64);
        assert(duplicate is RefuseDuplicateMint);
        assert(foreign matches RetirementInventoryDebt::Credential(debt) && debt == 29);
        assert(ordinary matches RetirementInventoryDebt::Credential(debt) && debt == 31);
        assert(channel matches RetirementInventoryDebt::Channel(debt) && debt == 37);
        assert(home matches RetirementInventoryDebt::Home(debt) && debt == 41);
        assert(pool matches RetirementInventoryDebt::Pool(debt) && debt == 43);
    }

    pub fn check_retirement_pool_guard() {
        let existing = retirement_pool_guard(Some(13u64), 29u64);
        assert(existing matches RetirementPoolGuard::Prefetch { prefetch, key } && prefetch == 13 && key == 29); // checks retirement_pool_guard_rule as retirement_pool_guard with retirement_inventory_client::check_retirement_pool_guard in retirement_inventory::keeps_exact_retirement_inventory_and_debt_routes
        let direct = retirement_pool_guard(None::<u64>, 37u64);
        assert(direct matches RetirementPoolGuard::Inventory(key) && key == 37);
    }

    pub fn check_retirement_adopted_claim() {
        let duplicate = retirement_adopted_claim(Some(23u64), 29u64);
        assert(duplicate is None); // checks retirement_adopted_claim_rule as retirement_adopted_claim with retirement_inventory_client::check_retirement_adopted_claim in retirement_inventory::keeps_exact_retirement_inventory_and_debt_routes
        let found = retirement_adopted_claim(None::<u64>, 29u64);
        assert(found == Some(29));
    }

    pub fn check_retirement_issuance_accounted() {
        let absent = retirement_issuance_accounted(false, false, false);
        let issued = retirement_issuance_accounted(true, false, false);
        assert(!absent && issued); // checks retirement_issuance_accounted_rule as retirement_issuance_accounted with retirement_inventory_client::check_retirement_issuance_accounted in retirement_inventory::keeps_exact_retirement_inventory_and_debt_routes
        let history = retirement_issuance_accounted(false, true, false);
        let predecessor = retirement_issuance_accounted(false, false, true);
        assert(history && predecessor);
    }

    pub fn check_retirement_inventory_issuance() {
        proof { reveal_strlit("owner"); reveal_strlit("sandbox"); reveal_strlit("foreign"); }
        let foreign = retirement_inventory_issuance(RetirementIssuanceScope {
            owner: "owner", sandbox: "foreign", expected_owner: "owner", expected_sandbox: "sandbox", managed: true,
        }, Some(41u64), true);
        assert(foreign is ForeignCustody); // checks retirement_inventory_issuance_rule as retirement_inventory_issuance with retirement_inventory_client::check_retirement_inventory_issuance in retirement_inventory::keeps_original_retirement_credential_custody
        let prepared = retirement_inventory_issuance(RetirementIssuanceScope {
            owner: "owner", sandbox: "sandbox", expected_owner: "owner", expected_sandbox: "sandbox", managed: true,
        }, Some(43u64), false);
        let legacy = retirement_inventory_issuance(RetirementIssuanceScope {
            owner: "owner", sandbox: "sandbox", expected_owner: "owner", expected_sandbox: "sandbox", managed: true,
        }, None::<u64>, true);
        let missing = retirement_inventory_issuance(RetirementIssuanceScope {
            owner: "owner", sandbox: "sandbox", expected_owner: "owner", expected_sandbox: "sandbox", managed: true,
        }, None::<u64>, false);
        let supplied = retirement_inventory_issuance(RetirementIssuanceScope {
            owner: "owner", sandbox: "sandbox", expected_owner: "owner", expected_sandbox: "sandbox", managed: false,
        }, Some(45u64), true);
        assert(prepared matches RetirementInventoryIssuance::Prepared(mint) && mint == 43);
        assert(legacy is CoveredLegacy && missing is MissingMigrationDebt && supplied is ForeignCustody);
    }

    pub fn check_retirement_inventory_key() {
        let foreign = retirement_inventory_key(Some(11), 2, Some((19, 53u64)));
        assert(foreign is ReadHistory); // checks retirement_inventory_key_rule as retirement_inventory_key with retirement_inventory_client::check_retirement_inventory_key in retirement_inventory::keeps_original_retirement_credential_custody
        let exact = retirement_inventory_key(Some(19), 2, Some((19, 53u64)));
        let duplicate = retirement_inventory_key(None, 1, Some((19, 53u64)));
        let history = retirement_inventory_key(None, 2, Some((19, 53u64)));
        assert(exact matches RetirementInventoryKey::Bind(issuer) && issuer == 53);
        assert(duplicate is SkipDuplicate && history is ReadHistory);
    }

    pub fn check_retirement_material_checks_connection() {
        let foreign = retirement_material_checks_connection(Some(11), 19);
        assert(!foreign); // checks retirement_material_checks_connection_rule as retirement_material_checks_connection with retirement_inventory_client::check_retirement_material_checks_connection in retirement_inventory::keeps_original_retirement_credential_custody
        let exact = retirement_material_checks_connection(Some(19), 19);
        let missing = retirement_material_checks_connection(None, 19);
        assert(exact && !missing);
    }

    pub fn check_retirement_material_connection() {
        let mismatch = retirement_material_connection(false, Some(23u64));
        assert(mismatch == Err(())); // checks retirement_material_connection_rule as retirement_material_connection with retirement_inventory_client::check_retirement_material_connection in retirement_inventory::keeps_original_retirement_credential_custody
        let exact = retirement_material_connection(true, Some(23u64));
        let missing = retirement_material_connection(true, None::<u64>);
        assert(exact == Ok(Some(23)) && missing == Ok(None));
    }

    pub fn check_retirement_credential_binding() {
        proof {
            reveal_strlit("original"); reveal_strlit("issuer"); reveal_strlit("digest");
            reveal_strlit("wrong"); reveal_strlit("fallback"); reveal_strlit("exact");
        }
        let issuance = 19u64;
        let mint = retirement_credential_binding(RetirementCredentialTarget::Mint {
            operation: "original", issuer: "issuer", digest: "digest",
        }, RetirementOriginalCredential {
            issuance: Some((&issuance, "original", "digest")), issuer: "issuer",
            connection: Some("fallback"), grant: Some(31u64),
        });
        assert(mint.issuance == Some(&issuance) && mint.grant == Some(31)); // checks retirement_credential_binding_rule as retirement_credential_binding with retirement_inventory_client::check_retirement_credential_binding in retirement_inventory::keeps_original_retirement_credential_custody
        let exact_key = retirement_credential_binding(RetirementCredentialTarget::Key { issued: true, connection: Some("exact") }, RetirementOriginalCredential {
            issuance: Some((&issuance, "original", "digest")), issuer: "issuer",
            connection: Some("fallback"), grant: Some(31u64),
        });
        let fallback_key = retirement_credential_binding(RetirementCredentialTarget::Key { issued: true, connection: None }, RetirementOriginalCredential {
            issuance: Some((&issuance, "original", "digest")), issuer: "issuer",
            connection: Some("fallback"), grant: Some(31u64),
        });
        let rejected = retirement_credential_binding(RetirementCredentialTarget::Mint { operation: "original", issuer: "wrong", digest: "digest" }, RetirementOriginalCredential {
            issuance: Some((&issuance, "original", "digest")), issuer: "issuer",
            connection: Some("fallback"), grant: Some(31u64),
        });
        assert(exact_key.connection matches Some(connection) && connection@ == "exact"@);
        assert(fallback_key.connection matches Some(connection) && connection@ == "fallback"@);
        assert(rejected.issuance is None && rejected.connection is None && rejected.grant is None);
    }

    pub fn check_retirement_debt_plan_inputs() {
        let ready = retirement_debt_plan_inputs(Some(13u64), Some(17u64));
        assert(ready == Some((13, 17))); // checks retirement_debt_plan_inputs_rule as retirement_debt_plan_inputs with retirement_inventory_client::check_retirement_debt_plan_inputs in retirement_inventory::keeps_exact_retirement_debt_plan_and_pending_fallback
        let missing_parent = retirement_debt_plan_inputs(None::<u64>, Some(17u64));
        let missing_keys = retirement_debt_plan_inputs(Some(13u64), None::<u64>);
        assert(missing_parent is None && missing_keys is None);
    }

    pub fn check_retirement_credential_debt() {
        let targets = [19u64, 23];
        let new = retirement_credential_debt(None::<u64>, &targets);
        assert(new matches RetirementCredentialDebt::New(captured) && captured@ == targets@); // checks retirement_credential_debt_rule as retirement_credential_debt with retirement_inventory_client::check_retirement_credential_debt in retirement_inventory::keeps_exact_retirement_debt_plan_and_pending_fallback
        let transferred = retirement_credential_debt(Some(31u64), &targets);
        let empty: [u64; 0] = [];
        let no_effect = retirement_credential_debt(None::<u64>, &empty);
        assert(transferred matches RetirementCredentialDebt::Transfer { guard, targets: captured } && guard == 31 && captured@ == targets@);
        assert(no_effect is None);
    }

    pub fn check_retirement_debt_group() {
        let no_effect = retirement_debt_group(None::<u64>, 0);
        assert(no_effect is NoEffect); // checks retirement_debt_group_rule as retirement_debt_group with retirement_inventory_client::check_retirement_debt_group in retirement_inventory::keeps_exact_retirement_debt_plan_and_pending_fallback
        let existing = retirement_debt_group(None::<u64>, 2);
        let new = retirement_debt_group(Some(29u64), 2);
        assert(existing is Existing);
        assert(new matches RetirementDebtGroup::Write(intent) && intent == 29);
    }

    pub fn check_retirement_debt_key_present() {
        proof { reveal_strlit("foreign"); reveal_strlit("near"); reveal_strlit("admitted"); }
        let keys = ["foreign", "near", "admitted"];
        let found = retirement_debt_key_present(&keys, "admitted");
        assert(found); // checks retirement_debt_key_present_rule as retirement_debt_key_present with retirement_inventory_client::check_retirement_debt_key_present in retirement_inventory::keeps_exact_retirement_debt_plan_and_pending_fallback
        let empty: [&str; 0] = [];
        let absent = retirement_debt_key_present(&empty, "admitted");
        assert(!absent);
    }

    pub fn check_retirement_seals_credential() {
        proof { reveal_strlit("foreign"); reveal_strlit("admitted"); }
        let refs = ["foreign", "admitted"];
        let empty: [&str; 0] = [];
        let existing = retirement_seals_credential(true, &refs, "admitted");
        assert(!existing); // checks retirement_seals_credential_rule as retirement_seals_credential with retirement_inventory_client::check_retirement_seals_credential in retirement_inventory::keeps_exact_retirement_debt_plan_and_pending_fallback
        let needs = retirement_seals_credential(false, &refs, "admitted");
        let absent = retirement_seals_credential(false, &empty, "admitted");
        assert(needs && !absent);
    }

    pub fn check_retirement_nonempty_targets() {
        let targets = [13u64, 17u64];
        let pending = retirement_nonempty_targets(&targets);
        assert(pending matches Some(actual) && actual@ == targets@); // checks retirement_nonempty_targets_rule as retirement_nonempty_targets with retirement_inventory_client::check_retirement_nonempty_targets in retirement_inventory::keeps_exact_retirement_debt_plan_and_pending_fallback
        let empty: [u64; 0] = [];
        let absent = retirement_nonempty_targets(&empty);
        assert(absent is None);
    }

    pub fn check_retirement_debt_dedup() {
        proof { reveal_strlit("same-key"); }
        let base = RetirementDebtReference { key: "same-key", kind: CompensationDebtKind::CredentialRevoke, origin_fence: 17 };
        let other_fence = RetirementDebtReference { origin_fence: 19, ..base };
        let other_kind = RetirementDebtReference { kind: CompensationDebtKind::ChannelUnbind, ..base };
        let ordered = [base, base, other_fence, other_kind, base];
        let retained = retirement_debt_dedup(&ordered);
        assert(retained@[0] && !retained@[1] && retained@[2] && retained@[3] && retained@[4]); // checks retirement_debt_dedup_rule as retirement_debt_dedup with retirement_inventory_client::check_retirement_debt_dedup in retirement_inventory::keeps_exact_retirement_debt_plan_and_pending_fallback
    }
}
