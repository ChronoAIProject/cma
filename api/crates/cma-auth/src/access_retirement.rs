//! Application retirement after the owner's attempt. Each observation selects
//! the next effect or the disposition of the original attempt.
use crate::person_access::{app_may_end_key, StoredAccess};
use crate::rules::{browser_expiry_is_live, valid_provider_key_id};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("access_retirement_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Recovery {
    pub retiring: bool,
    pub owns_work: bool,
    pub managed: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Scope<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub issuer: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum OwnerAttempt {
    Hold { reauthorization: bool },
    Retry { reauthorization: bool },
    Other,
    Managed { approval_needed: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Issuance<'a> {
    pub operation: &'a str,
    pub digest: &'a str,
    pub generation: u64,
    pub valid_operation: bool,
    pub valid_digest: bool,
    pub valid_issuer: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Entry<'a> {
    pub reference: Option<(usize, bool)>,
    pub granted_at_ms: Option<u64>,
    pub mint: Option<(&'a str, &'a str)>,
    pub issuance: Option<Issuance<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Observation<'a> {
    Begin {
        owner: OwnerAttempt,
        configured: bool,
    },
    /// Validate the seal before the domain selects the single covered key.
    Seal {
        owner: &'a str,
        sealed_owner: &'a str,
        sandbox: &'a str,
        sealed_sandbox: &'a str,
        entries: &'a [Entry<'a>],
        distinct: usize,
        same_targets: bool,
    },
    BeforeParent {
        claim: bool,
    },
    Parent {
        present: bool,
    },
    Locate {
        id: &'a str,
        current: bool,
        pending: bool,
        debt: bool,
        recovery: Recovery,
    },
    Debt {
        owner: OwnerAttempt,
        expected: Scope<'a>,
        actual: Scope<'a>,
        recovery: Recovery,
        id: &'a str,
        access: Option<StoredAccess>,
        claim: bool,
    },
    Managed {
        owner: OwnerAttempt,
        expected: Scope<'a>,
        /// No issuance, an unprepared issuance, or a prepared issuance.
        issuance: Option<Option<Scope<'a>>>,
        recovery: Recovery,
        displaced: bool,
        named: bool,
        access: Option<StoredAccess>,
        claim: bool,
    },
    Unreadable,
    Absent,
    Row {
        valid: bool,
        owner: &'a str,
        subject: &'a str,
    },
    Lease {
        remaining_nanos: Option<u128>,
    },
    Client {
        lengths: Option<(usize, usize)>,
        id: &'a str,
    },
    Response {
        status: Option<u16>,
    },
    AfterDelete {
        claim: bool,
        ended: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Keep,
    CheckSeal,
    Covered,
    ReadParent,
    ReadAccess,
    CheckLease,
    ReadStored,
    Locate,
    InspectCustody,
    Located { displaced: bool, named: bool },
    Access(Option<StoredAccess>),
    LostClaim,
    Retry,
    EndKey,
    Delete,
    Ended,
    Settle,
}

// Rule — Only an exhausted owner and a covered key under a current claim permit application retirement. Recheck the claim even on refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_rule(observation, result)))]
pub fn retirement(observation: Observation<'_>) -> Action {
    use Action::*;
    let recoverable = match observation {
        Observation::Locate { recovery, .. }
        | Observation::Debt { recovery, .. }
        | Observation::Managed { recovery, .. } => {
            recovery.retiring && recovery.owns_work && recovery.managed
        }
        _ => false,
    };
    let (approval_needed, named, issuer, parent, claim, access) = match observation {
        Observation::Begin { owner, configured } => {
            if !configured {
                return Keep;
            }
            return match owner {
                OwnerAttempt::Hold {
                    reauthorization: true,
                }
                | OwnerAttempt::Retry {
                    reauthorization: true,
                } => CheckSeal,
                OwnerAttempt::Managed {
                    approval_needed: true,
                } => Locate,
                _ => Keep,
            };
        }
        Observation::Seal {
            owner,
            sealed_owner,
            sandbox,
            sealed_sandbox,
            entries,
            distinct,
            same_targets,
        } => {
            if owner != sealed_owner
                || sandbox != sealed_sandbox
                || entries.is_empty()
                || entries.len() != distinct
                || !same_targets
            {
                return Keep;
            }
            let mut i = 0;
            #[cfg_attr(verus_keep_ghost, verus_spec(
                invariant i <= entries.len(),
                    observation == (Observation::Seal { owner, sealed_owner, sandbox, sealed_sandbox, entries, distinct, same_targets }),
                    forall |j: int| 0 <= j < i ==> sealed_entry(#[trigger] entries@[j]),
                decreases entries.len() - i,
            ))]
            while i < entries.len() {
                let entry = &entries[i];
                let issued = match entry.issuance {
                    None => entry.granted_at_ms.is_none() && entry.reference.is_none(),
                    Some(issue) => {
                        issue.generation > 0
                            && issue.generation <= i64::MAX as u64
                            && issue.valid_operation
                            && issue.valid_issuer
                            && issue.valid_digest
                            && match entry.mint {
                                None => true,
                                Some((operation, digest)) => {
                                    operation == issue.operation && digest == issue.digest
                                }
                            }
                    }
                };
                if !issued
                    || entry.granted_at_ms == Some(0)
                    || matches!(entry.reference, Some((len, whitespace)) if len == 0 || len > 128 || whitespace)
                {
                    #[cfg(verus_keep_ghost)]
                    ::vstd::prelude::proof! {
                        assert(!sealed_entry(entries@[i as int]));
                    }
                    return Keep;
                }
                i += 1;
            }
            return Covered;
        }
        Observation::BeforeParent { claim } => return if claim { ReadParent } else { LostClaim },
        Observation::Parent { present } => return if present { ReadAccess } else { Keep },
        Observation::Locate {
            id,
            current,
            pending,
            debt,
            ..
        } => {
            let displaced = debt && !current && !pending;
            let valid = valid_provider_key_id(id);
            return if valid && !displaced && recoverable {
                InspectCustody
            } else {
                Located {
                    displaced,
                    named: valid && displaced,
                }
            };
        }
        Observation::Debt {
            owner,
            expected,
            actual,
            recovery: _,
            id,
            access,
            claim,
        } => (
            matches!(
                owner,
                OwnerAttempt::Hold {
                    reauthorization: true
                } | OwnerAttempt::Retry {
                    reauthorization: true
                }
            ),
            valid_provider_key_id(id),
            actual.issuer == expected.issuer,
            recoverable && actual.owner == expected.owner && actual.sandbox == expected.sandbox,
            claim,
            access,
        ),
        Observation::Managed {
            owner,
            expected,
            issuance,
            recovery,
            displaced,
            named,
            access,
            claim,
        } => {
            let issuer = match issuance {
                Some(Some(record)) => {
                    record.sandbox == expected.sandbox
                        && record.owner == expected.owner
                        && record.issuer == expected.issuer
                }
                Some(None) => false,
                None => recovery.managed,
            };
            (
                matches!(
                    owner,
                    OwnerAttempt::Managed {
                        approval_needed: true
                    }
                ),
                named,
                issuer,
                recoverable || (recovery.managed && displaced),
                claim,
                access,
            )
        }
        Observation::Unreadable => return Access(None),
        Observation::Absent => return Access(Some(StoredAccess::Absent)),
        Observation::Row {
            valid,
            owner,
            subject,
        } => {
            return if valid && subject == owner {
                CheckLease
            } else {
                Access(None)
            };
        }
        Observation::Lease { remaining_nanos } => {
            return if browser_expiry_is_live(remaining_nanos) {
                Access(None)
            } else {
                ReadStored
            };
        }
        Observation::Client { lengths, id } => {
            let provided = [b'p', b'r', b'o', b'v', b'i', b'd', b'e', b'd', b'-'];
            return if matches!(lengths, Some((client, secret)) if client > 0 && secret > 0)
                && valid_provider_key_id(id)
                && id != "."
                && id != ".."
                && !id.as_bytes().starts_with(&provided)
            {
                Delete
            } else {
                Keep
            };
        }
        Observation::Response { status } => return if status == Some(200) { Ended } else { Keep },
        Observation::AfterDelete { claim, ended } => {
            return if !claim {
                LostClaim
            } else if ended {
                Settle
            } else {
                Keep
            };
        }
    };
    if app_may_end_key(approval_needed, named, issuer, parent, claim, access) {
        EndKey
    } else if !claim {
        LostClaim
    } else if approval_needed && matches!(access, None | Some(StoredAccess::Working)) {
        Retry
    } else {
        Keep
    }
}
