//! Select the original evidence and custody routes for retirement inventory capture.

use cma_sandbox_domain::status::SandboxStatus;
use cma_types::operation_keys::CompensationDebtKind;

use super::retirement_parent_custody::rules::RetirementDebtReference;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_inventory_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementInventoryRead<T> {
    Fetch,
    Prefetched(T),
}

/// Rule — Respect a present prefetch, including an explicitly empty result.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures retirement_inventory_read_rule(prefetch, read)))]
pub fn retirement_inventory_read<T>(prefetch: Option<T>) -> RetirementInventoryRead<T> {
    match prefetch {
        None => RetirementInventoryRead::Fetch,
        Some(observed) => RetirementInventoryRead::Prefetched(observed),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RetirementStoredLease {
    Absent,
    Null,
    Present,
}

/// Rule — Infer the prior migrated release only for the original lease-less Failed parent.
#[cfg_attr(verus_keep_ghost, verus_spec(release => ensures retirement_migrated_release_rule(slot_released, status, lease, next_fence, release)))]
pub fn retirement_migrated_release(
    slot_released: Option<bool>,
    status: SandboxStatus,
    lease: RetirementStoredLease,
    next_fence: u64,
) -> Option<u64> {
    if matches!(slot_released, Some(true))
        && matches!(status, SandboxStatus::Failed)
        && matches!(
            lease,
            RetirementStoredLease::Absent | RetirementStoredLease::Null
        )
    {
        next_fence.checked_sub(1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementInventoryDebt<R> {
    RefuseDuplicateMint,
    PredecessorMint(R),
    Credential(R),
    Channel(R),
    Home(R),
    Pool(R),
}

/// Rule — Route the already-qualified reference to its original inventory group.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures retirement_inventory_debt_rule(kind, has_mint_marker, resource, sandbox, mint_already_seen, reference, route)))]
pub fn retirement_inventory_debt<R>(
    kind: CompensationDebtKind,
    has_mint_marker: bool,
    resource: Option<&str>,
    sandbox: &str,
    mint_already_seen: bool,
    reference: R,
) -> RetirementInventoryDebt<R> {
    use CompensationDebtKind::{
        ChannelUnbind, CredentialRevoke, HomeStorageRelease, PoolClaimCleanup,
    };
    if matches!(kind, CredentialRevoke)
        && has_mint_marker
        && matches!(resource, Some(id) if id == sandbox)
    {
        return if mint_already_seen {
            RetirementInventoryDebt::RefuseDuplicateMint
        } else {
            RetirementInventoryDebt::PredecessorMint(reference)
        };
    }
    match kind {
        CredentialRevoke => RetirementInventoryDebt::Credential(reference),
        ChannelUnbind => RetirementInventoryDebt::Channel(reference),
        HomeStorageRelease => RetirementInventoryDebt::Home(reference),
        PoolClaimCleanup => RetirementInventoryDebt::Pool(reference),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementPoolGuard<P, K> {
    Prefetch { prefetch: P, key: K },
    Inventory(K),
}

/// Rule — Keep the exact guard key on the same prefetched or direct inventory route.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures retirement_pool_guard_rule(prefetched, key, route)))]
pub fn retirement_pool_guard<P, K>(prefetched: Option<P>, key: K) -> RetirementPoolGuard<P, K> {
    match prefetched {
        Some(prefetch) => RetirementPoolGuard::Prefetch { prefetch, key },
        None => RetirementPoolGuard::Inventory(key),
    }
}

/// Rule — Record only one exact adopted Claim for the original Home.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures retirement_adopted_claim_rule(existing, found, next)))]
pub fn retirement_adopted_claim<C>(existing: Option<C>, found: C) -> Option<C> {
    match existing {
        Some(_) => None,
        None => Some(found),
    }
}

/// Rule — An issuance marker may be backed by any of the three original sources of authority.
#[cfg_attr(verus_keep_ghost, verus_spec(accounted => ensures retirement_issuance_accounted_rule(issuance_present, historical_mint, prepared_predecessor, accounted)))]
pub fn retirement_issuance_accounted(
    issuance_present: bool,
    historical_mint: bool,
    prepared_predecessor: bool,
) -> bool {
    issuance_present || historical_mint || prepared_predecessor
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementIssuanceScope<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub expected_owner: &'a str,
    pub expected_sandbox: &'a str,
    pub managed: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementInventoryIssuance<I> {
    ForeignCustody,
    MissingMigrationDebt,
    CoveredLegacy,
    Prepared(I),
}

/// Rule — Check issuance custody before using its exact identity or requiring migrated evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures retirement_inventory_issuance_rule(scope, prepared, legacy_covered, route)))]
pub fn retirement_inventory_issuance<I>(
    scope: RetirementIssuanceScope<'_>,
    prepared: Option<I>,
    legacy_covered: bool,
) -> RetirementInventoryIssuance<I> {
    if scope.owner != scope.expected_owner
        || scope.sandbox != scope.expected_sandbox
        || !scope.managed
    {
        return RetirementInventoryIssuance::ForeignCustody;
    }
    match prepared {
        Some(mint) => RetirementInventoryIssuance::Prepared(mint),
        None if legacy_covered => RetirementInventoryIssuance::CoveredLegacy,
        None => RetirementInventoryIssuance::MissingMigrationDebt,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementInventoryKey<I> {
    SkipDuplicate,
    ReadHistory,
    Bind(I),
}

/// Rule — Keep the original issuer only for its own generation and consult history otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures retirement_inventory_key_rule(generation, generation_count, issued, route)))]
pub fn retirement_inventory_key<I>(
    generation: Option<u64>,
    generation_count: usize,
    issued: Option<(u64, I)>,
) -> RetirementInventoryKey<I> {
    if generation.is_none() && generation_count == 1 {
        return RetirementInventoryKey::SkipDuplicate;
    }
    match issued {
        Some((issued_generation, issuer)) if generation == Some(issued_generation) => {
            RetirementInventoryKey::Bind(issuer)
        }
        _ => RetirementInventoryKey::ReadHistory,
    }
}

/// Rule — Compare original issuer connection only for the matching credential generation.
#[cfg_attr(verus_keep_ghost, verus_spec(check => ensures retirement_material_checks_connection_rule(issued, generation, check)))]
pub fn retirement_material_checks_connection(issued: Option<u64>, generation: u64) -> bool {
    issued == Some(generation)
}

/// Rule — Require the exact matched connection before taking its original route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_material_connection_rule(exact, route, result)))]
pub fn retirement_material_connection<R>(exact: bool, route: Option<R>) -> Result<Option<R>, ()> {
    if exact {
        Ok(route)
    } else {
        Err(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementCredentialTarget<'a> {
    Mint {
        operation: &'a str,
        issuer: &'a str,
        digest: &'a str,
    },
    Key {
        issued: bool,
        connection: Option<&'a str>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementOriginalCredential<'a, I, G> {
    pub issuance: Option<(&'a I, &'a str, &'a str)>,
    pub issuer: &'a str,
    pub connection: Option<&'a str>,
    pub grant: Option<G>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementCredentialBinding<'a, I, G> {
    pub issuance: Option<&'a I>,
    pub connection: Option<&'a str>,
    pub grant: Option<G>,
}

/// Rule — Attach issuance, connection and grant only to the exact original mint or issued key.
#[cfg_attr(verus_keep_ghost, verus_spec(binding => ensures retirement_credential_binding_rule(target, original, binding)))]
pub fn retirement_credential_binding<'a, I, G>(
    target: RetirementCredentialTarget<'a>,
    original: RetirementOriginalCredential<'a, I, G>,
) -> RetirementCredentialBinding<'a, I, G> {
    let (authorized, connection) = match target {
        RetirementCredentialTarget::Mint {
            operation,
            issuer,
            digest,
        } => (
            issuer == original.issuer
                && matches!(original.issuance, Some((_, id, request))
                if id == operation && request == digest),
            original.connection,
        ),
        RetirementCredentialTarget::Key { issued, connection } => (
            issued,
            match connection {
                Some(exact) => Some(exact),
                None => original.connection,
            },
        ),
    };
    if !authorized {
        return RetirementCredentialBinding {
            issuance: None,
            connection: None,
            grant: None,
        };
    }
    let issuance = match original.issuance {
        Some((issued, _, _)) => Some(issued),
        None => None,
    };
    RetirementCredentialBinding {
        issuance,
        connection,
        grant: original.grant,
    }
}

/// Rule — Use the in-memory planner only with the retained parent and original known keys.
#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures retirement_debt_plan_inputs_rule(parent, known, ready)))]
pub fn retirement_debt_plan_inputs<P, K>(parent: Option<P>, known: Option<K>) -> Option<(P, K)> {
    match (parent, known) {
        (Some(parent), Some(known)) => Some((parent, known)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementCredentialDebt<'a, G, T> {
    Transfer { guard: G, targets: &'a [T] },
    New(&'a [T]),
    None,
}

/// Rule — A retained mint guard always takes the transfer route. Otherwise only a nonempty target list requires a new debt.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retirement_credential_debt_rule(guard, targets, plan)))]
pub fn retirement_credential_debt<G, T>(
    guard: Option<G>,
    targets: &[T],
) -> RetirementCredentialDebt<'_, G, T> {
    match guard {
        Some(guard) => RetirementCredentialDebt::Transfer { guard, targets },
        None if targets.is_empty() => RetirementCredentialDebt::None,
        None => RetirementCredentialDebt::New(targets),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementDebtGroup<P> {
    Write(P),
    Existing,
    NoEffect,
}

/// Rule — Preserve a new debt intent, retain existing debts, or record an empty group as no effect.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retirement_debt_group_rule(pending, earlier_count, plan)))]
pub fn retirement_debt_group<P>(
    pending: Option<P>,
    earlier_count: usize,
) -> RetirementDebtGroup<P> {
    match pending {
        Some(intent) => RetirementDebtGroup::Write(intent),
        None if earlier_count == 0 => RetirementDebtGroup::NoEffect,
        None => RetirementDebtGroup::Existing,
    }
}

/// Rule — Use the complete original key list to find an already sealed debt.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures retirement_debt_key_present_rule(keys, expected, found)))]
pub fn retirement_debt_key_present(keys: &[&str], expected: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= keys@.len(),
            forall|prior: int| 0 <= prior < index ==> (#[trigger] keys@[prior])@ != expected@,
        decreases keys@.len() - index,
    ))]
    while index < keys.len() {
        if keys[index] == expected {
            return true;
        }
        index += 1;
    }
    false
}

/// Rule — Seal the new credential debt only if the original transfer did not already seal it.
#[cfg_attr(verus_keep_ghost, verus_spec(seal => ensures retirement_seals_credential_rule(sealed_in_transfer, expected_keys, admitted_key, seal)))]
pub fn retirement_seals_credential(
    sealed_in_transfer: bool,
    expected_keys: &[&str],
    admitted_key: &str,
) -> bool {
    !sealed_in_transfer && retirement_debt_key_present(expected_keys, admitted_key)
}

/// Rule — Add an intent only for a nonempty original target list.
#[cfg_attr(verus_keep_ghost, verus_spec(chosen => ensures retirement_nonempty_targets_rule(targets, chosen)))]
pub fn retirement_nonempty_targets<T>(targets: &[T]) -> Option<&[T]> {
    if targets.is_empty() {
        None
    } else {
        Some(targets)
    }
}

/// Rule — Keep the first of each run of exact debt references in the existing key order.
#[cfg_attr(verus_keep_ghost, verus_spec(keep => ensures retirement_debt_dedup_rule(ordered, keep)))]
pub fn retirement_debt_dedup(ordered: &[RetirementDebtReference<'_>]) -> Vec<bool> {
    let mut keep = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= ordered@.len(), keep@.len() == index,
            forall|i: int| 0 <= i < index ==> (#[trigger] keep@[i]) == retained_debt_reference_at(ordered@, i),
        decreases ordered@.len() - index,
    ))]
    while index < ordered.len() {
        let current = &ordered[index];
        let retain = if index == 0 {
            true
        } else {
            let previous = &ordered[index - 1];
            previous.key != current.key
                || previous.kind as u8 != current.kind as u8
                || previous.origin_fence != current.origin_fence
        };
        keep.push(retain);
        index += 1;
    }
    keep
}
