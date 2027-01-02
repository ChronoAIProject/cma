//! Decide which retained credential evidence the Account worker can use.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_debt_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DebtRoute {
    MigratedCredential,
    VerifyMigratedIdentity,
    NativeCredential,
    WalkNative,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures provider_debt_route_rule(kind, resource_kind, resource_id, operation, route),
))]
pub fn debt_route(
    kind: &str,
    resource_kind: bool,
    resource_id: bool,
    operation: bool,
) -> DebtRoute {
    match (
        resource_kind || resource_id || operation,
        kind == "credential_revoke",
    ) {
        (false, true) => DebtRoute::MigratedCredential,
        (false, false) => DebtRoute::VerifyMigratedIdentity,
        (true, true) => DebtRoute::NativeCredential,
        (true, false) => DebtRoute::WalkNative,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NativePayload {
    MintGuard,
    Targets,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures provider_debt_payload_rule(fields, has_mint, plan),
))]
pub fn native_payload(fields: usize, has_mint: bool) -> NativePayload {
    if fields == 1 && has_mint {
        NativePayload::MintGuard
    } else {
        NativePayload::Targets
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum DebtTarget<'a> {
    Mint(&'a str),
    Key(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DebtField<'a> {
    Target(DebtTarget<'a>),
    Invalid,
    Descend,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures provider_debt_field_rule(field, string, action),
))]
pub fn debt_field<'a>(field: &str, string: Option<&'a str>) -> DebtField<'a> {
    if field == "mint_op_id" {
        match string {
            Some(value) => DebtField::Target(DebtTarget::Mint(value)),
            None => DebtField::Invalid,
        }
    } else if field == "provider_key_id" {
        match string {
            Some(value) => DebtField::Target(DebtTarget::Key(value)),
            None => DebtField::Invalid,
        }
    } else {
        DebtField::Descend
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(id =>
    ensures provider_debt_identity_rule(value, nonblank, control, id),
))]
pub fn debt_identity(value: &str, nonblank: bool, control: bool) -> Option<&str> {
    if nonblank && !control {
        Some(value)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct NativeTargets<'a> {
    pub prefix: Vec<DebtTarget<'a>>,
    pub complete: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures provider_debt_native_targets_rule(observed@, selected),
))]
pub fn native_targets<'a>(observed: &[Option<DebtTarget<'a>>]) -> NativeTargets<'a> {
    let mut prefix = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(), prefix@.len() == index,
            forall |i: int| 0 <= i < index ==> #[trigger] observed@[i] == Some(prefix@[i]),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        let Some(target) = observed[index] else {
            return NativeTargets {
                prefix,
                complete: false,
            };
        };
        prefix.push(target);
        index += 1;
    }
    NativeTargets {
        prefix,
        complete: !observed.is_empty(),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MigratedCredential<'a> {
    Invalid,
    Continue {
        mint: Option<&'a str>,
        missing_proof: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures provider_debt_migrated_rule(mint, prior_missing, unobserved, plan),
))]
pub fn migrated_credential<'a>(
    mint: Option<DebtTarget<'a>>,
    prior_missing: bool,
    unobserved: bool,
) -> MigratedCredential<'a> {
    let mint = match mint {
        Some(DebtTarget::Mint(id)) => Some(id),
        Some(DebtTarget::Key(_)) => return MigratedCredential::Invalid,
        None => None,
    };
    MigratedCredential::Continue {
        mint,
        missing_proof: prior_missing || unobserved,
    }
}
