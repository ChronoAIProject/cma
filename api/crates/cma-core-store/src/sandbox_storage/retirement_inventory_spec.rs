verus! {
    pub open spec fn retirement_inventory_read_rule<T>(prefetch: Option<T>, read: RetirementInventoryRead<T>) -> bool {
        match read {
            RetirementInventoryRead::Fetch => prefetch is None,
            RetirementInventoryRead::Prefetched(data) => prefetch == Some(data),
        }
    }

    pub open spec fn retirement_migrated_release_rule(
        slot_released: Option<bool>, status: SandboxStatus, lease: RetirementStoredLease,
        next_fence: u64, release: Option<u64>,
    ) -> bool {
        let released = slot_released matches Some(value) && value;
        let unleased = lease is Absent || lease is Null;
        let migrated = released && status is Failed && unleased && next_fence > 0;
        &&& ((release is Some) <==> migrated)
        &&& (release matches Some(prior) ==> prior as int + 1 == next_fence as int)
    }

    pub open spec fn retirement_inventory_debt_rule<R>(
        kind: CompensationDebtKind, has_mint_marker: bool, resource: Option<&str>,
        sandbox: &str, mint_already_seen: bool, reference: R, route: RetirementInventoryDebt<R>,
    ) -> bool {
        let predecessor = kind is CredentialRevoke && has_mint_marker
            && (resource matches Some(id) && id@ == sandbox@);
        match route {
            RetirementInventoryDebt::RefuseDuplicateMint => predecessor && mint_already_seen,
            RetirementInventoryDebt::PredecessorMint(debt) => predecessor && !mint_already_seen && debt == reference,
            RetirementInventoryDebt::Credential(debt) => kind is CredentialRevoke && !predecessor && debt == reference,
            RetirementInventoryDebt::Channel(debt) => kind is ChannelUnbind && debt == reference,
            RetirementInventoryDebt::Home(debt) => kind is HomeStorageRelease && debt == reference,
            RetirementInventoryDebt::Pool(debt) => kind is PoolClaimCleanup && debt == reference,
        }
    }

    pub open spec fn retirement_pool_guard_rule<P, K>(prefetched: Option<P>, key: K, route: RetirementPoolGuard<P, K>) -> bool {
        match route {
            RetirementPoolGuard::Prefetch { prefetch, key: original } => prefetched == Some(prefetch) && original == key,
            RetirementPoolGuard::Inventory(original) => prefetched is None && original == key,
        }
    }

    pub open spec fn retirement_adopted_claim_rule<C>(existing: Option<C>, found: C, next: Option<C>) -> bool {
        match next {
            None => existing is Some,
            Some(original) => existing is None && original == found,
        }
    }

    pub open spec fn retirement_issuance_accounted_rule(
        issuance_present: bool, historical_mint: bool, prepared_predecessor: bool, accounted: bool,
    ) -> bool {
        accounted == (issuance_present || historical_mint || prepared_predecessor)
    }

    pub open spec fn retirement_inventory_issuance_rule<I>(
        scope: RetirementIssuanceScope<'_>, prepared: Option<I>, legacy_covered: bool,
        route: RetirementInventoryIssuance<I>,
    ) -> bool {
        let owned = scope.owner@ == scope.expected_owner@ && scope.sandbox@ == scope.expected_sandbox@ && scope.managed;
        match route {
            RetirementInventoryIssuance::ForeignCustody => !owned,
            RetirementInventoryIssuance::MissingMigrationDebt => owned && prepared is None && !legacy_covered,
            RetirementInventoryIssuance::CoveredLegacy => owned && prepared is None && legacy_covered,
            RetirementInventoryIssuance::Prepared(mint) => owned && prepared == Some(mint),
        }
    }

    pub open spec fn retirement_inventory_key_rule<I>(
        generation: Option<u64>, generation_count: usize, issued: Option<(u64, I)>,
        route: RetirementInventoryKey<I>,
    ) -> bool {
        let duplicate = generation is None && generation_count == 1;
        let original = issued matches Some((issued_generation, _)) && generation == Some(issued_generation);
        match route {
            RetirementInventoryKey::SkipDuplicate => duplicate,
            RetirementInventoryKey::ReadHistory => !duplicate && !original,
            RetirementInventoryKey::Bind(issuer) => !duplicate
                && (issued matches Some((issued_generation, expected)) && generation == Some(issued_generation) && issuer == expected),
        }
    }

    pub open spec fn retirement_material_checks_connection_rule(issued: Option<u64>, generation: u64, check: bool) -> bool {
        check == (issued == Some(generation))
    }

    pub open spec fn retirement_material_connection_rule<R>(
        exact: bool, route: Option<R>, result: Result<Option<R>, ()>,
    ) -> bool {
        match result {
            Ok(stored) => exact && stored == route,
            Err(_) => !exact,
        }
    }

    pub open spec fn retirement_credential_binding_rule<I, G>(
        target: RetirementCredentialTarget<'_>, original: RetirementOriginalCredential<'_, I, G>,
        binding: RetirementCredentialBinding<'_, I, G>,
    ) -> bool {
        let authorized = match target {
            RetirementCredentialTarget::Mint { operation, issuer, digest } => issuer@ == original.issuer@
                && (original.issuance matches Some((_, id, request)) && id@ == operation@ && request@ == digest@),
            RetirementCredentialTarget::Key { issued, .. } => issued,
        };
        let expected_connection = match target {
            RetirementCredentialTarget::Key { connection: Some(exact), .. } => Some(exact),
            _ => original.connection,
        };
        if authorized {
            &&& (match original.issuance {
                Some((exact, _, _)) => binding.issuance == Some(exact),
                None => binding.issuance is None,
            })
            &&& binding.connection == expected_connection
            &&& binding.grant == original.grant
        } else {
            binding.issuance is None && binding.connection is None && binding.grant is None
        }
    }

    pub open spec fn retirement_debt_plan_inputs_rule<P, K>(
        parent: Option<P>, known: Option<K>, ready: Option<(P, K)>,
    ) -> bool {
        match ready {
            Some((retiring, keys)) => parent == Some(retiring) && known == Some(keys),
            None => parent is None || known is None,
        }
    }

    pub open spec fn retirement_credential_debt_rule<G, T>(
        guard: Option<G>, targets: &[T], plan: RetirementCredentialDebt<'_, G, T>,
    ) -> bool {
        match plan {
            RetirementCredentialDebt::Transfer { guard: original, targets: captured } =>
                guard == Some(original) && captured@ == targets@,
            RetirementCredentialDebt::New(captured) => guard is None && targets@.len() > 0 && captured@ == targets@,
            RetirementCredentialDebt::None => guard is None && targets@.len() == 0,
        }
    }

    pub open spec fn retirement_debt_group_rule<P>(pending: Option<P>, earlier_count: usize, plan: RetirementDebtGroup<P>) -> bool {
        match plan {
            RetirementDebtGroup::Write(intent) => pending == Some(intent),
            RetirementDebtGroup::Existing => pending is None && earlier_count > 0,
            RetirementDebtGroup::NoEffect => pending is None && earlier_count == 0,
        }
    }

    pub open spec fn retirement_debt_key_present_rule(keys: &[&str], expected: &str, found: bool) -> bool {
        found == (exists|i: int| 0 <= i < keys@.len() && (#[trigger] keys@[i])@ == expected@)
    }

    pub open spec fn retirement_seals_credential_rule(
        sealed_in_transfer: bool, expected_keys: &[&str], admitted_key: &str, seal: bool,
    ) -> bool {
        let admitted = exists|i: int| 0 <= i < expected_keys@.len() && (#[trigger] expected_keys@[i])@ == admitted_key@;
        seal == (!sealed_in_transfer && admitted)
    }

    pub open spec fn retirement_nonempty_targets_rule<T>(targets: &[T], chosen: Option<&[T]>) -> bool {
        match chosen {
            None => targets@.len() == 0,
            Some(original) => targets@.len() > 0 && original@ == targets@,
        }
    }

    pub open spec fn retained_debt_reference_at(ordered: Seq<RetirementDebtReference<'_>>, index: int) -> bool {
        index == 0 || ordered[index - 1].key@ != ordered[index].key@
            || ordered[index - 1].kind as u8 != ordered[index].kind as u8
            || ordered[index - 1].origin_fence != ordered[index].origin_fence
    }

    pub open spec fn retirement_debt_dedup_rule(ordered: &[RetirementDebtReference<'_>], keep: Vec<bool>) -> bool {
        &&& keep@.len() == ordered@.len()
        &&& forall|i: int| 0 <= i < ordered@.len() ==> (#[trigger] keep@[i]) == retained_debt_reference_at(ordered@, i)
    }
}
