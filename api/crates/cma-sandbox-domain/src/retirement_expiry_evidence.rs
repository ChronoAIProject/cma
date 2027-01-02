//! Identify the exact managed credential custody that an expiry can settle.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_expiry_evidence_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExpiryIssuance<'a> {
    pub operation: &'a str,
    pub digest: &'a str,
    pub generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ExpiryTarget<'a> {
    Key {
        issuer: &'a str,
        id: &'a str,
    },
    Mint {
        issuer: &'a str,
        operation: &'a str,
        digest: &'a str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SealedExpiryTarget<'a> {
    pub target: ExpiryTarget<'a>,
    pub issuance: Option<ExpiryIssuance<'a>>,
}

/// Return the only Key's position when its issuance covers every sealed target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures covered_expiry_key_rule(targets, result)))]
pub fn covered_expiry_key(targets: &[SealedExpiryTarget<'_>]) -> Option<usize> {
    let mut key = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= targets.len(),
            key is Some ==> key->0 < index,
            forall |i: int| 0 <= i < index ==>
                ((#[trigger] targets@[i]).target is Key <==> key == Some(i as usize)),
        decreases targets.len() - index,
    ))]
    while index < targets.len() {
        if matches!(targets[index].target, ExpiryTarget::Key { .. }) {
            if let Some(_first) = key {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(targets@[_first as int].target is Key);
                    assert(targets@[index as int].target is Key);
                    assert forall |candidate: int| !#[trigger] valid_expiry_key(targets@, candidate) by {
                        if valid_expiry_key(targets@, candidate) {
                            assert(candidate == _first as int);
                            assert(candidate == index as int);
                        }
                    }
                }
                return None;
            }
            key = Some(index);
        }
        index += 1;
    }
    let Some(key) = key else { return None };
    let Some(issuance) = targets[key].issuance else {
        return None;
    };
    let ExpiryTarget::Key {
        issuer,
        id: _key_id,
    } = targets[key].target
    else {
        return None;
    };

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= targets.len(), key < targets.len(),
            valid_expiry_key(targets@, key as int),
            forall |i: int| 0 <= i < index ==>
                expiry_target_covered(targets@[key as int], #[trigger] targets@[i]),
            targets@[key as int].issuance == Some(issuance),
            expiry_key_identity(targets@[key as int].target) == Some((issuer@, _key_id@)),
        decreases targets.len() - index,
    ))]
    while index < targets.len() {
        let entry = &targets[index];
        if let ExpiryTarget::Mint {
            issuer: actual,
            operation,
            digest,
        } = entry.target
        {
            let Some(mint) = entry.issuance else {
                return None;
            };
            if actual != issuer
                || operation != issuance.operation
                || digest != issuance.digest
                || mint.operation != issuance.operation
                || mint.digest != issuance.digest
                || mint.generation != issuance.generation
            {
                return None;
            }
        }
        index += 1;
    }
    Some(key)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AcceptedExpiryIdentity<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub issuer: &'a str,
    pub issuance: ExpiryIssuance<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementExpiryEvidence<'a> {
    Accepted {
        sealed: AcceptedExpiryIdentity<'a>,
        is_accepted: bool,
        recorded: Option<AcceptedExpiryIdentity<'a>>,
    },
    CreatedAt {
        accepted: &'a str,
        material: Option<&'a str>,
    },
    Material {
        generation: u64,
        qualified_generation: Option<u64>,
        key: &'a str,
        material_key: &'a str,
        connection: Option<&'a str>,
        material_connection: Option<&'a str>,
    },
    Receipt {
        key: ExpiryTarget<'a>,
        issuance: ExpiryIssuance<'a>,
        receipt_key: ExpiryTarget<'a>,
        receipt_issuance: ExpiryIssuance<'a>,
        bound_ms: i64,
    },
}

/// Match the original identity fields at each step before checking elapsed time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == retirement_expiry_evidence_rule(evidence)))]
pub fn retirement_expiry_evidence_matches(evidence: RetirementExpiryEvidence<'_>) -> bool {
    match evidence {
        RetirementExpiryEvidence::Accepted {
            sealed,
            is_accepted,
            recorded,
        } => {
            let Some(recorded) = recorded else {
                return false;
            };
            is_accepted
                && sealed.sandbox == recorded.sandbox
                && sealed.owner == recorded.owner
                && sealed.issuer == recorded.issuer
                && sealed.issuance.operation == recorded.issuance.operation
                && sealed.issuance.digest == recorded.issuance.digest
                && sealed.issuance.generation == recorded.issuance.generation
        }
        RetirementExpiryEvidence::CreatedAt { accepted, material } => {
            matches!(material, Some(created) if created == accepted)
        }
        RetirementExpiryEvidence::Material {
            generation,
            qualified_generation,
            key,
            material_key,
            connection,
            material_connection,
        } => {
            qualified_generation == Some(generation)
                && key == material_key
                && match connection {
                    None => true,
                    Some(required) => {
                        matches!(material_connection, Some(actual) if actual == required)
                    }
                }
        }
        RetirementExpiryEvidence::Receipt {
            key,
            issuance,
            receipt_key,
            receipt_issuance,
            bound_ms,
        } => {
            let same_key = match (key, receipt_key) {
                (
                    ExpiryTarget::Key { issuer, id },
                    ExpiryTarget::Key {
                        issuer: actual_issuer,
                        id: actual_id,
                    },
                ) => issuer == actual_issuer && id == actual_id,
                _ => false,
            };
            same_key
                && issuance.operation == receipt_issuance.operation
                && issuance.digest == receipt_issuance.digest
                && issuance.generation == receipt_issuance.generation
                && bound_ms > 0
        }
    }
}

// Rule — A covered credential debt for this Sandbox names either one key or one issued key that covers every mint.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures covered_retirement_key_rule(credential, same_sandbox, covered, targets, result)
))]
pub fn covered_retirement_key(
    credential: bool,
    same_sandbox: bool,
    covered: bool,
    targets: &[SealedExpiryTarget<'_>],
) -> Option<usize> {
    if !credential || !same_sandbox || !covered {
        return None;
    }
    if targets.len() == 1 {
        return match targets[0].target {
            ExpiryTarget::Key { .. } => Some(0),
            ExpiryTarget::Mint { .. } => None,
        };
    }
    covered_expiry_key(targets)
}
