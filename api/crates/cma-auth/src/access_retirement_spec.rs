use vstd::string::StringSliceAdditionalSpecFns;
use crate::rules::provider_key_id_rule;

verus! {

pub open spec fn same_scope(a: Scope<'_>, b: Scope<'_>) -> bool {
    (a.owner@, a.sandbox@, a.issuer@) == (b.owner@, b.sandbox@, b.issuer@)
}

pub open spec fn retirement_authority(
    assent: bool, covered: bool, claim: bool, access: Option<StoredAccess>, result: Action,
) -> bool {
    let exhausted = access == Some(StoredAccess::Absent) || access == Some(StoredAccess::UsedUp);
    &&& result is LostClaim <==> !claim
    &&& result is Retry <==> claim && assent && !exhausted
    &&& result is Keep <==> claim && (!assent || (exhausted && !covered))
    &&& result is EndKey <==> claim && assent && exhausted && covered
}

pub open spec fn sealed_entry(entry: Entry<'_>) -> bool {
    &&& entry.reference is Some ==> (1 <= (entry.reference->0).0 <= 128 && !(entry.reference->0).1)
    &&& entry.granted_at_ms != Some(0u64)
    &&& match entry.issuance {
        None => entry.reference is None && entry.granted_at_ms is None,
        Some(issue) => {
            &&& 1 <= issue.generation <= 9_223_372_036_854_775_807
            &&& issue.valid_operation && issue.valid_issuer && issue.valid_digest
            &&& entry.mint is Some ==> ((entry.mint->0).0@, (entry.mint->0).1@) == (issue.operation@, issue.digest@)
        }
    }
}

pub open spec fn owner_path(owner: OwnerAttempt) -> Action {
    match owner {
        OwnerAttempt::Hold { reauthorization } | OwnerAttempt::Retry { reauthorization } =>
            if reauthorization { Action::CheckSeal } else { Action::Keep },
        OwnerAttempt::Managed { approval_needed } =>
            if approval_needed { Action::Locate } else { Action::Keep },
        OwnerAttempt::Other => Action::Keep,
    }
}

pub open spec fn recovering(parent: Recovery) -> bool {
    parent.managed && parent.retiring && parent.owns_work
}

pub open spec fn retirement_rule(observation: Observation<'_>, result: Action) -> bool {
    match observation {
        Observation::Begin { owner, configured } =>
            result == if configured { owner_path(owner) } else { Action::Keep },
        Observation::Seal { owner, sealed_owner, sandbox, sealed_sandbox, entries, distinct, same_targets } => {
            let exact = owner@ == sealed_owner@ && sandbox@ == sealed_sandbox@ && same_targets
                && 0 < distinct == entries@.len()
                && forall |i: int| 0 <= i < entries@.len() ==> sealed_entry(#[trigger] entries@[i]);
            &&& result is Covered <==> exact
            &&& result is Keep <==> !exact
        }
        Observation::BeforeParent { claim } => result == if claim { Action::ReadParent } else { Action::LostClaim },
        Observation::Parent { present } => result == if present { Action::ReadAccess } else { Action::Keep },
        Observation::Locate { id, local, recovery } => {
            let displaced = crate::retirement_custody::displaced_key(id, local);
            let valid = provider_key_id_rule(id.spec_bytes());
            let inspect = valid && recovering(recovery) && !displaced;
            &&& result is InspectCustody <==> inspect
            &&& !inspect ==> result == (Action::Located { displaced, named: displaced && valid })
        }
        Observation::Debt { owner, expected, actual, recovery, id, access, claim } => {
            let assent = owner_path(owner) is CheckSeal;
            retirement_authority(assent, recovering(recovery) && same_scope(expected, actual)
                && provider_key_id_rule(id.spec_bytes()), claim, access, result)
        }
        Observation::Managed { owner, expected, issuance, recovery, displaced, named, access, claim } => {
            let assent = owner_path(owner) is Locate;
            let consistent = issuance is None || (issuance->0 is Some && same_scope(expected, issuance->0->0));
            retirement_authority(assent, recovery.managed && (recovering(recovery) || displaced) && named && consistent, claim, access, result)
        }
        Observation::Unreadable => result == Action::Access(None),
        Observation::Absent => result == Action::Access(Some(StoredAccess::Absent)),
        Observation::Row { valid, owner, subject } =>
            result == if valid && owner@ == subject@ { Action::CheckLease } else { Action::Access(None) },
        Observation::Lease { remaining_nanos } =>
            result == if remaining_nanos is Some && remaining_nanos->0 > 0 { Action::Access(None) } else { Action::ReadStored },
        Observation::Client { lengths, id } => {
            let reserved = seq![b'p', b'r', b'o', b'v', b'i', b'd', b'e', b'd', b'-'].is_prefix_of(id.spec_bytes());
            let credentials = lengths is Some && (lengths->0).0 != 0 && (lengths->0).1 != 0;
            let allowed = credentials && provider_key_id_rule(id.spec_bytes())
                && id@ != "."@ && id@ != ".."@ && !reserved;
            &&& result is Delete <==> allowed
            &&& result is Keep <==> !allowed
        }
        Observation::Response { status } => result == if status == Some(200u16) { Action::Ended } else { Action::Keep },
        Observation::AfterDelete { claim, ended } => {
            &&& result is LostClaim <==> !claim
            &&& result is Settle <==> claim && ended
            &&& result is Keep <==> claim && !ended
        }
    }
}

}
