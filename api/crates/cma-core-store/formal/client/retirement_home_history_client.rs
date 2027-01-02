use cma_core_store::sandbox_storage::retirement_home_history::*;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_types::operation_keys::CompensationDebtKind;
use layer3_adapter::agent_sandbox::NativePoolMember;
use vstd::prelude::*;

verus! {
    pub fn check_retirement_combined_home() {
        let combined = retirement_combined_home(Some((17u64, true)), Some(19u64));
        let legacy = retirement_combined_home(Some((17u64, false)), Some(19u64));
        assert(combined == Some((17, 19)) && legacy is None); // checks retirement_combined_home_rule as retirement_combined_home with retirement_home_history_client::check_retirement_combined_home in retirement_home_history::original_home_routes
    }

    pub fn check_retirement_confirmed_home_identity() {
        let native = retirement_confirmed_home_identity(Some((Some("member"), "pod-uid")), ("storage", "pvc"));
        let legacy = retirement_confirmed_home_identity(None, ("storage", "pvc"));
        let missing = retirement_confirmed_home_identity(Some((None, "pod-uid")), ("storage", "pvc"));
        assert((native matches Some((name, uid)) && name@ == "member"@ && uid@ == "pod-uid"@) && (legacy matches Some((name, uid)) && name@ == "storage"@ && uid@ == "pvc"@) && missing is None); // checks retirement_confirmed_home_identity_rule as retirement_confirmed_home_identity with retirement_home_history_client::check_retirement_confirmed_home_identity in retirement_home_history::original_home_routes
    }

    pub fn check_retirement_native_runtime_identity() {
        let exact = retirement_native_runtime_identity(Some((Some("member"), "pod-uid")));
        let no_member = retirement_native_runtime_identity(Some((None, "pod-uid")));
        let absent = retirement_native_runtime_identity(None);
        assert((exact matches Some((name, uid)) && name@ == "member"@ && uid@ == "pod-uid"@) && no_member is None && absent is None); // checks retirement_native_runtime_identity_rule as retirement_native_runtime_identity with retirement_home_history_client::check_retirement_native_runtime_identity in retirement_home_history::original_home_routes
    }

    pub fn check_retirement_home_reservation() {
        let old = retirement_home_reservation(true, Some(17u64), 19u64);
        let fresh = retirement_home_reservation(false, None::<u64>, 19u64);
        let absent = retirement_home_reservation(true, None::<u64>, 19u64);
        assert((old matches RetirementHomeReservation::Retained(existing) && existing == 17) && (fresh matches RetirementHomeReservation::Unconfirmed(request) && request == 19) && absent is Absent); // checks retirement_home_reservation_rule as retirement_home_reservation with retirement_home_history_client::check_retirement_home_reservation in retirement_home_history::original_home_routes
    }

    pub fn check_retirement_home_payload_source() {
        let legacy: RetirementLegacyHome<u64, u64> = RetirementLegacyHome::Confirmed(17);
        let grouped = retirement_home_payload_source(Some(19u64), legacy);
        let confirmed = retirement_home_payload_source(None::<u64>, legacy);
        let reserved = retirement_home_payload_source(None::<u64>, RetirementLegacyHome::<u64, u64>::Reservation(23));
        let dispatched = retirement_home_payload_source(None::<u64>, RetirementLegacyHome::<u64, u64>::Dispatched);
        assert((grouped matches RetirementHomePayload::Grouped(actual) && actual == 19) && (confirmed matches RetirementHomePayload::Confirmed(actual) && actual == 17) && (reserved matches RetirementHomePayload::Reservation(actual) && actual == 23) && dispatched is NoLegacyForm); // checks retirement_home_payload_source_rule as retirement_home_payload_source with retirement_home_history_client::check_retirement_home_payload_source in retirement_home_history::original_home_routes
    }

    pub fn check_retirement_optional_home_identity() {
        proof { reveal_strlit("old"); reveal_strlit("new"); }
        let absent = retirement_optional_home_identity(None, Some("new"));
        let equal = retirement_optional_home_identity(Some("old"), Some("old"));
        let different = retirement_optional_home_identity(Some("old"), Some("new"));
        let missing = retirement_optional_home_identity(Some("old"), None);
        assert(absent && equal && !different && !missing); // checks retirement_optional_home_identity_rule as retirement_optional_home_identity with retirement_home_history_client::check_retirement_optional_home_identity in retirement_home_history::exact_cleanup_authority
    }

    pub fn check_retirement_cleanup_claim() {
        proof { reveal_strlit("claim"); reveal_strlit("uid"); reveal_strlit("wrong"); reveal_strlit("member"); }
        let accepted = retirement_cleanup_claim("claim", "uid", None, "claim", "uid", Some("member"));
        let bad_name = retirement_cleanup_claim("wrong", "uid", None, "claim", "uid", Some("member"));
        let bad_uid = retirement_cleanup_claim("claim", "wrong", None, "claim", "uid", Some("member"));
        let bad_assignment = retirement_cleanup_claim("claim", "uid", Some("wrong"), "claim", "uid", Some("member"));
        assert(accepted && !bad_name && !bad_uid && !bad_assignment); // checks retirement_cleanup_claim_rule as retirement_cleanup_claim with retirement_home_history_client::check_retirement_cleanup_claim in retirement_home_history::exact_cleanup_authority
    }

    pub fn check_retirement_cleanup_member() {
        proof { reveal_strlit("pod"); reveal_strlit("pvc"); reveal_strlit("wrong"); }
        let accepted = retirement_cleanup_member("pod", None, "pod", Some("pvc"));
        let bad_uid = retirement_cleanup_member("wrong", None, "pod", Some("pvc"));
        let bad_pvc = retirement_cleanup_member("pod", Some("wrong"), "pod", Some("pvc"));
        assert(accepted && !bad_uid && !bad_pvc); // checks retirement_cleanup_member_rule as retirement_cleanup_member with retirement_home_history_client::check_retirement_cleanup_member in retirement_home_history::exact_cleanup_authority
    }

    pub fn check_retirement_cleanup_member_index() {
        proof { reveal_strlit("front"); reveal_strlit("member"); reveal_strlit("missing"); }
        let members = [
            NativePoolMember { name: "front".to_string(), uid: "front-uid".to_string(), pvc_uid: None },
            NativePoolMember { name: "member".to_string(), uid: "original".to_string(), pvc_uid: None },
            NativePoolMember { name: "member".to_string(), uid: "later".to_string(), pvc_uid: None },
        ];
        let first = retirement_cleanup_member_index(&members, "member");
        let absent = retirement_cleanup_member_index(&members, "missing");
        assert(!member_has_name(&members, 0, "member"));
        assert(member_has_name(&members, 1, "member"));
        assert(!member_has_name(&members, 0, "missing"));
        assert(!member_has_name(&members, 1, "missing"));
        assert(!member_has_name(&members, 2, "missing"));
        assert(first == Some(1) && absent is None); // checks retirement_cleanup_member_index_rule as retirement_cleanup_member_index with retirement_home_history_client::check_retirement_cleanup_member_index in retirement_home_history::exact_cleanup_authority
    }

    pub fn check_retirement_historical_credential() {
        let migrated = retirement_historical_credential(Some(17), 1, 0, true);
        let exact = retirement_historical_credential(None, 0, 1, false);
        let two = retirement_historical_credential(None, 0, 2, true);
        let multiple = retirement_historical_credential(Some(17), 2, 0, true);
        assert(migrated && exact && !two && !multiple); // checks retirement_historical_credential_rule as retirement_historical_credential with retirement_home_history_client::check_retirement_historical_credential in retirement_home_history::ordered_history_and_coverage
    }

    pub fn check_retirement_historical_credential_key() {
        proof { reveal_strlit("original"); reveal_strlit("foreign"); }
        let exact = retirement_historical_credential_key(Some("original"), "original");
        let foreign = retirement_historical_credential_key(Some("foreign"), "original");
        let mint = retirement_historical_credential_key(None, "original");
        assert(exact && !foreign && !mint); // checks retirement_historical_credential_key_rule as retirement_historical_credential_key with retirement_home_history_client::check_retirement_historical_credential_key in retirement_home_history::ordered_history_and_coverage
    }

    pub fn check_retirement_provision_covered() {
        proof { reveal_strlit("original"); reveal_strlit("different"); }
        let retained = retirement_provision_covered(Some((17, "original")), Some("original"), 17);
        let wrong_op = retirement_provision_covered(Some((17, "original")), Some("different"), 17);
        let wrong_generation = retirement_provision_covered(Some((17, "original")), Some("original"), 19);
        let no_op = retirement_provision_covered(Some((17, "original")), None, 17);
        assert(retained && !wrong_op && !wrong_generation && !no_op); // checks retirement_provision_covered_rule as retirement_provision_covered with retirement_home_history_client::check_retirement_provision_covered in retirement_home_history::ordered_history_and_coverage
    }

    pub fn check_retirement_home_at() {
        let superseded = [19u64, 23];
        let current = 17u64;
        let detached = 29u64;
        let first = retirement_home_at(Some(&current), &superseded, Some(&detached), 0);
        let second = retirement_home_at(Some(&current), &superseded, Some(&detached), 1);
        let third = retirement_home_at(Some(&current), &superseded, Some(&detached), 2);
        let fourth = retirement_home_at(Some(&current), &superseded, Some(&detached), 3);
        let done = retirement_home_at(Some(&current), &superseded, Some(&detached), 4);
        assert((first matches Some(RetirementHomeSource::Current(home)) && *home == 17) && (second matches Some(RetirementHomeSource::Superseded(home)) && *home == 19) && (third matches Some(RetirementHomeSource::Superseded(home)) && *home == 23) && (fourth matches Some(RetirementHomeSource::Detached(home)) && *home == 29) && done is None); // checks retirement_home_at_rule as retirement_home_at with retirement_home_history_client::check_retirement_home_at in retirement_home_history::ordered_history_and_coverage
        let without_current = retirement_home_at(None, &superseded, Some(&detached), 0);
        assert(without_current matches Some(RetirementHomeSource::Superseded(home)) && *home == 19);
    }

    pub fn check_retirement_inspect_home() {
        let released = retirement_inspect_home(true, true, false, false);
        let replaced = retirement_inspect_home(false, false, false, true);
        let receipted = retirement_inspect_home(false, true, false, true);
        let reserved = retirement_inspect_home(false, false, true, true);
        let unrelated = retirement_inspect_home(false, false, false, false);
        assert(!released && !replaced && receipted && reserved && unrelated); // checks retirement_inspect_home_rule as retirement_inspect_home with retirement_home_history_client::check_retirement_inspect_home in retirement_home_history::ordered_history_and_coverage
    }

    pub fn check_retirement_home_dispatch() {
        let legacy = retirement_home_dispatch(true, 0, false);
        let concrete = retirement_home_dispatch(false, 1, false);
        let current = retirement_home_dispatch(false, 0, true);
        let detached = retirement_home_dispatch(false, 0, false);
        assert(legacy is KeepTargets && concrete is KeepTargets && current is ReadCurrentDispatch && detached is UncoveredHome); // checks retirement_home_dispatch_rule as retirement_home_dispatch with retirement_home_history_client::check_retirement_home_dispatch in retirement_home_history::ordered_history_and_coverage
    }

    pub fn check_retirement_dispatch_lease() {
        proof { reveal_strlit("provisioning"); reveal_strlit("failed"); reveal_strlit("ready"); }
        let provisioning = retirement_dispatch_lease(Some("provisioning"), MajorOpKind::ProvisionSandbox);
        let failed = retirement_dispatch_lease(Some("failed"), MajorOpKind::ProvisionSandbox);
        let ready = retirement_dispatch_lease(Some("ready"), MajorOpKind::ProvisionSandbox);
        let wrong_kind = retirement_dispatch_lease(Some("failed"), MajorOpKind::RetireSandbox);
        let missing = retirement_dispatch_lease(None, MajorOpKind::ProvisionSandbox);
        assert(provisioning && failed && !ready && !wrong_kind && !missing); // checks retirement_dispatch_lease_rule as retirement_dispatch_lease with retirement_home_history_client::check_retirement_dispatch_lease in retirement_home_history::ordered_history_and_coverage
    }

    pub fn check_retirement_history_record() {
        let home = retirement_history_record(CompensationDebtKind::HomeStorageRelease, false);
        let original = retirement_history_record(CompensationDebtKind::CredentialRevoke, false);
        let owner = retirement_history_record(CompensationDebtKind::CredentialRevoke, true);
        let channel = retirement_history_record(CompensationDebtKind::ChannelUnbind, true);
        let pool = retirement_history_record(CompensationDebtKind::PoolClaimCleanup, false);
        assert(home is Home && original is MigratedCredential && owner is CredentialTargets && channel is Ignore && pool is Ignore); // checks retirement_history_record_rule as retirement_history_record with retirement_home_history_client::check_retirement_history_record in retirement_home_history::ordered_history_and_coverage
    }

    pub fn check_retirement_migrated_credential_history() {
        let prior = retirement_migrated_credential_history(true, false, false, (true, false));
        let minted = retirement_migrated_credential_history(true, false, true, (false, false));
        let uncertain = retirement_migrated_credential_history(true, true, false, (false, false));
        let other = retirement_migrated_credential_history(false, true, true, (false, false));
        assert(prior == Some((true, false)) && minted == Some((false, true)) && uncertain == Some((true, true)) && other is None); // checks retirement_migrated_credential_history_rule as retirement_migrated_credential_history with retirement_home_history_client::check_retirement_migrated_credential_history in retirement_home_history::ordered_history_and_coverage
    }

    pub fn check_retirement_detached_dispatch() {
        proof { reveal_strlit("original"); reveal_strlit("wrong"); }
        let bad_op = retirement_detached_dispatch(Some("wrong"), "original", None, 17);
        let missing = retirement_detached_dispatch(None, "original", None, 17);
        let read = retirement_detached_dispatch(Some("original"), "original", None, 17);
        let bad_fence = retirement_detached_dispatch(Some("original"), "original", Some(19), 17);
        let allocation = retirement_detached_dispatch(Some("original"), "original", Some(17), 17);
        assert(bad_op is Refused && missing is Refused && read is ReadFence && bad_fence is Refused && allocation is ReadAllocation); // checks retirement_detached_dispatch_rule as retirement_detached_dispatch with retirement_home_history_client::check_retirement_detached_dispatch in retirement_home_history::detached_home_custody
    }

    pub fn check_retirement_detached_source() {
        let original = retirement_detached_source(Some(19u64), true);
        let published = retirement_detached_source(None::<u64>, true);
        let missing = retirement_detached_source(None::<u64>, false);
        assert((original matches RetirementDetachedSource::Stored(value) && value == 19) && published is AlreadyPublished && missing is Missing); // checks retirement_detached_source_rule as retirement_detached_source with retirement_home_history_client::check_retirement_detached_source in retirement_home_history::detached_home_custody
    }

    pub fn check_retirement_adopted_home_request() {
        proof { reveal_strlit("claim"); reveal_strlit("pool"); reveal_strlit("foreign"); }
        let original = ("claim", 17, "pool");
        let exact = retirement_adopted_home_request(original, original);
        let claim = retirement_adopted_home_request(("foreign", 17, "pool"), original);
        let generation = retirement_adopted_home_request(("claim", 19, "pool"), original);
        let pool = retirement_adopted_home_request(("claim", 17, "foreign"), original);
        assert(exact && !claim && !generation && !pool); // checks retirement_adopted_home_request_rule as retirement_adopted_home_request with retirement_home_history_client::check_retirement_adopted_home_request in retirement_home_history::detached_home_custody
    }

    pub fn check_retirement_adopted_home_member() {
        proof { reveal_strlit("member"); reveal_strlit("foreign"); reveal_strlit(""); }
        let exact = retirement_adopted_home_member(Some("member"), Some("member"));
        let allowed = retirement_adopted_home_member(Some("member"), None);
        let wrong = retirement_adopted_home_member(Some("foreign"), Some("member"));
        let empty = retirement_adopted_home_member(Some(""), None);
        let missing = retirement_adopted_home_member(None, None);
        assert(exact && allowed && !wrong && !empty && !missing); // checks retirement_adopted_home_member_rule as retirement_adopted_home_member with retirement_home_history_client::check_retirement_adopted_home_member in retirement_home_history::detached_home_custody
    }

    pub fn check_retirement_detached_identity() {
        proof { reveal_strlit("pvc-uid"); reveal_strlit("foreign"); }
        let original = RetirementDetachedIdentity {
            claim_name: "claim", claim_uid: "claim-uid",
            sandbox_name: Some("sandbox"), sandbox_uid: "sandbox-uid",
            pvc_name: "pvc", pvc_uid: "pvc-uid", pool_id: "pool", image: "image",
        };
        let exact = retirement_detached_identity(original, original);
        let missing = retirement_detached_identity(original, RetirementDetachedIdentity { sandbox_name: None, ..original });
        let foreign = retirement_detached_identity(RetirementDetachedIdentity { pvc_uid: "foreign", ..original }, original);
        assert(exact && !missing && !foreign); // checks retirement_detached_identity_rule as retirement_detached_identity with retirement_home_history_client::check_retirement_detached_identity in retirement_home_history::detached_home_custody
    }
}
