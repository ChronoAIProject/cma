verus! {
pub open spec fn original_home_dispatch_rule(
    request: HomeRequestFacts<'_>, sandbox: &str, dispatch: (u64, &str), origin: (u64, &str), generation: u64, result: bool
) -> bool {
    exists|fence: bool| #[trigger] crate::outbox_home_rules::home_dispatch_fence_rule(dispatch, origin, generation, fence)
        && (result <==> (request.valid && request.scoped && !request.native && request.sandbox@ == sandbox@ && fence))
}
pub open spec fn confirmed_home_target_rule(
    home: &str, sandbox: &str, receipt: bool, allocation: (&str, &str), evidence: ConfirmedHomeEvidence<'_>, result: bool
) -> bool {
    &&& result ==> home@ == sandbox@ && receipt
    &&& home@ == sandbox@ && receipt ==> match evidence {
        ConfirmedHomeEvidence::Native { valid, member, member_uid } => exists|same: bool|
            #[trigger] crate::outbox_home_rules::confirmed_home_allocation_rule(allocation.0, allocation.1, member, member_uid, same)
                && (result <==> (valid && same)),
        ConfirmedHomeEvidence::Ordinary { reference, generation } =>
            result <==> (reference@ == allocation.0@ && generation@ == allocation.1@),
    }
}
pub open spec fn home_reservation_target_rule(home: &str, sandbox: &str, valid: bool, claim: Option<bool>, result: bool) -> bool {
    result <==> (home@ == sandbox@ && valid && claim != Some(false))
}
pub open spec fn home_reservation_finality_rule(evidence_id: &str, valid: bool, claim: Option<bool>, extends: bool, result: bool) -> bool {
    exists|fits: bool| #[trigger] crate::outbox_home_rules::home_evidence_id_size_rule(evidence_id, fits)
        && (result <==> (fits && valid && extends && claim != Some(false)))
}
pub open spec fn home_target_finality_rule(
    target: bool, evidence_id: &str, named: bool, debt_key: &str, shown: HomeProof<'_>, result: bool
) -> bool {
    exists|fits: bool| #[trigger] crate::outbox_home_rules::home_evidence_id_size_rule(evidence_id, fits)
        && (result <==> (target && named && fits && match shown {
            HomeProof::Confirmed => true,
            HomeProof::Dispatched { valid, original, operation, receipt_id } =>
                valid && original && operation@ == debt_key@
                    && receipt_id is Some && receipt_id->0@ == evidence_id@,
            HomeProof::Reservation { finished } => finished,
            HomeProof::Mismatched => false,
        }))
}
pub open spec fn mint_guard_payload_rule(resource: &DebtResource, fields: usize, key: &str, derived: &str, result: bool) -> bool {
    result <==> (resource is Sandbox && fields == 1 && key@ == derived@)
}
pub open spec fn mint_guard_identity_rule(resource: &DebtResource, debt_key: (&str, &str), mint_key: (&str, &str), result: bool) -> bool {
    result <==> (resource is Sandbox && debt_key.0@ == debt_key.1@ && mint_key.0@ == mint_key.1@)
}
pub open spec fn resource_is_sandbox_rule(resource: &DebtResource, result: bool) -> bool {
    result <==> resource is Sandbox
}
pub open spec fn retirement_resource_kind_rule(resource: &DebtResource, result: RetirementResourceKind) -> bool {
    match resource {
        DebtResource::Sandbox(_) => result is Sandbox,
        DebtResource::Workspace(_) => result is Workspace,
        DebtResource::Agent(_) => result is Agent,
    }
}
pub open spec fn stored_resource_rule(tag: &str, id: String, result: Option<DebtResource>) -> bool {
    match result {
        Some(DebtResource::Sandbox(named)) => tag@ == "sandbox"@ && named.0@ == id@,
        Some(DebtResource::Workspace(named)) => tag@ == "workspace"@ && named.0@ == id@,
        Some(DebtResource::Agent(named)) => tag@ == "agent"@ && named.0@ == id@,
        None => tag@ != "sandbox"@ && tag@ != "workspace"@ && tag@ != "agent"@,
    }
}
pub open spec fn stored_debt_kind_rule(text: &str, result: Option<CompensationDebtKind>) -> bool {
    match result {
        Some(CompensationDebtKind::CredentialRevoke) => text@ == "credential_revoke"@,
        Some(CompensationDebtKind::ChannelUnbind) => text@ == "channel_unbind"@,
        Some(CompensationDebtKind::HomeStorageRelease) => text@ == "home_storage_release"@,
        Some(CompensationDebtKind::PoolClaimCleanup) => text@ == "pool_claim_cleanup"@,
        None => text@ != "credential_revoke"@ && text@ != "channel_unbind"@ && text@ != "home_storage_release"@ && text@ != "pool_claim_cleanup"@,
    }
}
pub open spec fn debt_phase_rule(status: OutboxStatus, result: DebtPhase) -> bool {
    match status {
        OutboxStatus::GuardPending => result is GuardPending,
        OutboxStatus::Pending => result is Pending,
        OutboxStatus::Settled => result is Settled,
        OutboxStatus::DeadLetter => result is DeadLetter,
    }
}
pub open spec fn debt_class_rule(class: OutboxRowClass, result: DebtClass) -> bool {
    match class {
        OutboxRowClass::MintGuard => result is MintGuard,
        OutboxRowClass::CredentialRevoke => result is CredentialRevoke,
        OutboxRowClass::PoolClaimCleanup => result is PoolClaimCleanup,
        OutboxRowClass::Other => result is Other,
    }
}
pub open spec fn recorded_in_any_rule(first: bool, second: bool, third: bool, result: bool) -> bool {
    !result <==> (!first && !second && !third)
}
pub open spec fn copies_differ(one: RecordedText<'_>, other: RecordedText<'_>) -> bool {
    match (one, other) {
        (RecordedText::Text(one), RecordedText::Text(other)) => one@ != other@,
        _ => false,
    }
}
pub open spec fn repeated_identity_rule(home: RecordedText<'_>, request: RecordedText<'_>, receipt: RecordedText<'_>, result: RepeatedIdentity) -> bool {
    let both_read = !(home is Damaged) && !(request is Damaged);
    let receipt_read = both_read && !copies_differ(home, request);
    match result {
        RepeatedIdentity::Damaged => home is Damaged || request is Damaged || (receipt_read && receipt is Damaged),
        RepeatedIdentity::Different => both_read && (copies_differ(home, request) || copies_differ(home, receipt) || copies_differ(request, receipt)),
        RepeatedIdentity::Agreed => receipt_read && !(receipt is Damaged) && !copies_differ(home, receipt) && !copies_differ(request, receipt),
    }
}
pub open spec fn historical_home_recorded_rule(home: bool, runtime: bool, reservation: bool, result: bool) -> bool {
    !result <==> (!home && !runtime && !reservation)
}
pub open spec fn historical_generation_rule(generation: i64, result: bool) -> bool {
    result <==> generation as int >= 1
}
pub open spec fn historical_field_recorded_rule(stored: bool, null_is_absent: bool, null: bool, result: bool) -> bool {
    result <==> (stored && (null_is_absent ==> !null))
}
pub open spec fn historical_home_is_complete_rule(digest: bool, full: bool, pool: bool, authority: bool, result: bool) -> bool {
    !result <==> (!digest && !full && !pool && !authority)
}
pub open spec fn reference_only_receipt_rule(native: bool, full: bool, authority: bool, result: bool) -> bool {
    !result <==> (native || full || authority)
}
pub open spec fn historical_pool_identity_rule(pool: HistoricalPool, result: bool) -> bool {
    result <==> {
        &&& pool.home && pool.policy && pool.generation >= 1
        &&& pool.cleanup != Some(false) && pool.claims_agree != Some(false)
        &&& pool.claim matches Some(claim) ==> claim == (true, true)
        &&& pool.cleanup_claim matches Some(claim) ==> claim == (true, true)
    }
}
pub open spec fn historical_receipt_claims_rule(request: bool, claim: Option<bool>, cleanup_claim: Option<bool>, result: bool) -> bool {
    result <==> (request && claim != Some(false) && cleanup_claim != Some(false))
}
pub open spec fn same_generation_rule(recorded: i64, requested: i64, result: bool) -> bool {
    result <==> recorded as int == requested as int
}
pub open spec fn native_origin_is_valid_rule(claim: bool, request: bool, attachment: bool, result: bool) -> bool {
    !result <==> (!claim || !request || !attachment)
}
pub open spec fn identities_valid_rule(values: &[&str], result: bool) -> bool {
    if result {
        forall|i: int| 0 <= i < values@.len() ==> crate::outbox_claim_metadata::outbox_claim_member_rule(#[trigger] values@[i], true)
    } else {
        exists|i: int| 0 <= i < values@.len() && crate::outbox_claim_metadata::outbox_claim_member_rule(#[trigger] values@[i], false)
    }
}
pub open spec fn home_group_finality_rule(targets: usize, finals: &[bool], result: bool) -> bool {
    result <==> {
        &&& targets == finals@.len() && finals@.len() > 0
        &&& forall|i: int| 0 <= i < finals@.len() ==> #[trigger] finals@[i]
    }
}
pub open spec fn not_refused_rule(answer: Option<bool>, result: bool) -> bool {
    result <==> answer != Some(false)
}
}
