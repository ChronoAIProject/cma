verus! {
    pub open spec fn retirement_combined_home_rule<A, C>(
        attachment: Option<(A, bool)>, cleanup: Option<C>, combined: Option<(A, C)>,
    ) -> bool {
        match combined {
            Some((home, retained)) => (attachment matches Some((actual, native)) && actual == home && native)
                && cleanup == Some(retained),
            None => !(attachment matches Some((_, native)) && native && cleanup is Some),
        }
    }

    pub open spec fn retirement_confirmed_home_identity_rule<'a>(
        native: Option<(Option<&'a str>, &'a str)>, storage: (&'a str, &'a str),
        identity: Option<(&'a str, &'a str)>,
    ) -> bool {
        match native {
            Some((name, uid)) => match identity {
                Some((admitted, original_uid)) => name == Some(admitted) && original_uid == uid,
                None => name is None,
            },
            None => identity == Some(storage),
        }
    }

    pub open spec fn retirement_native_runtime_identity_rule<'a>(
        native: Option<(Option<&'a str>, &'a str)>, identity: Option<(&'a str, &'a str)>,
    ) -> bool {
        match identity {
            Some((name, uid)) => native == Some((Some(name), uid)),
            None => !(native matches Some((name, _)) && name is Some),
        }
    }

    pub open spec fn retirement_home_reservation_rule<C, R>(
        receipt_present: bool, retained: Option<C>, reservation: R, plan: RetirementHomeReservation<C, R>,
    ) -> bool {
        match plan {
            RetirementHomeReservation::Retained(cleanup) => retained == Some(cleanup),
            RetirementHomeReservation::Unconfirmed(original) => retained is None
                && !receipt_present && original == reservation,
            RetirementHomeReservation::Absent => retained is None && receipt_present,
        }
    }

    pub open spec fn retirement_home_payload_source_rule<G, C, R>(
        grouped: Option<G>, legacy: RetirementLegacyHome<C, R>, source: RetirementHomePayload<G, C, R>,
    ) -> bool {
        match source {
            RetirementHomePayload::Grouped(value) => grouped == Some(value),
            RetirementHomePayload::Confirmed(value) => grouped is None
                && legacy == RetirementLegacyHome::Confirmed(value),
            RetirementHomePayload::Reservation(value) => grouped is None
                && legacy == RetirementLegacyHome::Reservation(value),
            RetirementHomePayload::NoLegacyForm => grouped is None
                && legacy is Dispatched,
        }
    }

    pub open spec fn optional_home_identity_matches(stored: Option<&str>, expected: Option<&str>) -> bool {
        stored is None
            || (stored matches Some(saved) && (expected matches Some(actual) && saved@ == actual@))
    }

    pub open spec fn retirement_optional_home_identity_rule(
        stored: Option<&str>, expected: Option<&str>, matches: bool,
    ) -> bool {
        matches == optional_home_identity_matches(stored, expected)
    }

    pub open spec fn retirement_cleanup_claim_rule(
        name: &str, uid: &str, assigned: Option<&str>,
        expected_name: &str, expected_uid: &str, expected_assigned: Option<&str>, matches: bool,
    ) -> bool {
        matches == (name@ == expected_name@ && uid@ == expected_uid@
            && optional_home_identity_matches(assigned, expected_assigned))
    }

    pub open spec fn retirement_cleanup_member_rule(
        uid: &str, pvc: Option<&str>, expected_uid: &str, expected_pvc: Option<&str>, matches: bool,
    ) -> bool {
        matches == (uid@ == expected_uid@
            && optional_home_identity_matches(pvc, expected_pvc))
    }

    pub open spec fn member_has_name(members: &[NativePoolMember], index: int, name: &str) -> bool {
        members@[index].name@ == name@
    }

    pub open spec fn retirement_cleanup_member_index_rule(
        members: &[NativePoolMember], name: &str, found: Option<usize>,
    ) -> bool {
        let end = match found {
            Some(index) => index as int,
            None => members@.len() as int,
        };
        (forall |earlier: int| 0 <= earlier < end ==> !(#[trigger] member_has_name(members, earlier, name)))
            && (found matches Some(index) ==> index < members@.len() && member_has_name(members, index as int, name))
    }

    pub open spec fn retirement_historical_credential_rule(
        generation: Option<u64>, generation_count: usize, targets: usize,
        migrated_key: bool, covered: bool,
    ) -> bool {
        covered == (generation_count <= 1
            && ((generation is None && targets == 1) || (targets == 0 && migrated_key)))
    }

    pub open spec fn retirement_historical_credential_key_rule(
        stored: Option<&str>, key: &str, matches: bool,
    ) -> bool {
        matches == (stored matches Some(observed) && observed@ == key@)
    }

    pub open spec fn retirement_provision_covered_rule(
        reservation: Option<(u64, &str)>, operation: Option<&str>,
        cleanup_generation: u64, covered: bool,
    ) -> bool {
        covered == (reservation matches Some((generation, original_op))
            && (operation matches Some(op) && generation == cleanup_generation && op@ == original_op@))
    }

    pub open spec fn retirement_home_at_rule<'a, H, S>(
        current: Option<&'a H>, superseded: &'a [S], detached: Option<&'a H>,
        index: usize, source: Option<RetirementHomeSource<&'a H, &'a S>>,
    ) -> bool {
        let start = if current is Some { 1int } else { 0int };
        let position = index as int - start;
        if position < 0 {
            source matches Some(RetirementHomeSource::Current(home)) && current == Some(home)
        } else if position < superseded@.len() {
            source matches Some(RetirementHomeSource::Superseded(home))
                && home == &superseded@[position]
        } else if position == superseded@.len() {
            match source {
                Some(RetirementHomeSource::Detached(home)) => detached == Some(home),
                _ => source is None && detached is None,
            }
        } else {
            source is None
        }
    }

    pub open spec fn retirement_inspect_home_rule(
        released: bool, receipt_present: bool, pool_present: bool, same_detached_request: bool,
        inspect: bool,
    ) -> bool {
        inspect == (!released && !(same_detached_request && !receipt_present && !pool_present))
    }

    pub open spec fn retirement_home_dispatch_rule(
        prior_home: bool, target_count: usize, current_home: bool, plan: RetirementHomeDispatch,
    ) -> bool {
        match plan {
            RetirementHomeDispatch::KeepTargets => prior_home || target_count > 0,
            RetirementHomeDispatch::ReadCurrentDispatch => !prior_home && target_count == 0 && current_home,
            RetirementHomeDispatch::UncoveredHome => !prior_home && target_count == 0 && !current_home,
        }
    }

    pub open spec fn retirement_dispatch_lease_rule(
        status: Option<&str>, kind: MajorOpKind, allowed: bool,
    ) -> bool {
        allowed == ((status matches Some(value) && (value@ == "provisioning"@ || value@ == "failed"@))
            && kind is ProvisionSandbox)
    }

    pub open spec fn retirement_history_record_rule(
        kind: CompensationDebtKind, owner_tag_present: bool, route: RetirementHistoryRecord,
    ) -> bool {
        match route {
            RetirementHistoryRecord::Home => kind is HomeStorageRelease,
            RetirementHistoryRecord::CredentialTargets => kind is CredentialRevoke && owner_tag_present,
            RetirementHistoryRecord::MigratedCredential => kind is CredentialRevoke && !owner_tag_present,
            RetirementHistoryRecord::Ignore => kind is ChannelUnbind || kind is PoolClaimCleanup,
        }
    }

    pub open spec fn retirement_migrated_credential_history_rule(
        original_release: bool, unobserved: bool, mint_present: bool,
        prior: (bool, bool), state: Option<(bool, bool)>,
    ) -> bool {
        match state {
            Some((uncertain, minted)) => original_release
                && uncertain == (prior.0 || unobserved)
                && minted == (prior.1 || unobserved || mint_present),
            None => !original_release,
        }
    }

    pub open spec fn retirement_detached_dispatch_rule(
        operation: Option<&str>, original: &str, fence: Option<u64>, origin: u64,
        step: RetirementDetachedDispatch,
    ) -> bool {
        let admitted = operation matches Some(op) && op@ == original@;
        match step {
            RetirementDetachedDispatch::Refused => !admitted || (fence matches Some(value) && value != origin),
            RetirementDetachedDispatch::ReadFence => admitted && fence is None,
            RetirementDetachedDispatch::ReadAllocation => admitted && fence == Some(origin),
        }
    }

    pub open spec fn retirement_detached_source_rule<D>(
        stored: Option<D>, published: bool, source: RetirementDetachedSource<D>,
    ) -> bool {
        match source {
            RetirementDetachedSource::Stored(value) => stored == Some(value),
            RetirementDetachedSource::AlreadyPublished => stored is None && published,
            RetirementDetachedSource::Missing => stored is None && !published,
        }
    }

    pub open spec fn retirement_adopted_home_request_rule(
        receipt: (&str, u64, &str), original: (&str, u64, &str), matches: bool,
    ) -> bool {
        matches == (receipt.0@ == original.0@ && receipt.1 == original.1 && receipt.2@ == original.2@)
    }

    pub open spec fn retirement_adopted_home_member_rule(
        assigned: Option<&str>, original: Option<&str>, matches: bool,
    ) -> bool {
        matches == (assigned matches Some(name) && name@.len() > 0
            && optional_home_identity_matches(original, Some(name)))
    }

    pub open spec fn retirement_detached_identity_rule(
        stored: RetirementDetachedIdentity<'_>, original: RetirementDetachedIdentity<'_>,
        matches: bool,
    ) -> bool {
        matches == (stored.claim_name@ == original.claim_name@ && stored.claim_uid@ == original.claim_uid@
            && (stored.sandbox_name matches Some(name) && (original.sandbox_name matches Some(expected) && name@ == expected@))
            && stored.sandbox_uid@ == original.sandbox_uid@ && stored.pvc_name@ == original.pvc_name@
            && stored.pvc_uid@ == original.pvc_uid@ && stored.pool_id@ == original.pool_id@
            && stored.image@ == original.image@)
    }
}
