use crate::enforcement::{matches_at, same_bytes};
use crate::filesystem_rules::path_window;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub open spec fn trash_entry_rule(name: Seq<u8>, legacy: bool, result: TrashEntry) -> bool {
        let publication = matches_at(name, b".publish-"@, 0);
        let permit = matches_at(name, b".sweep-"@, 0);
        let held = matches_at(name, b"."@, 0) && !publication && !permit;
        let isolated = matches_at(name, b"~reclaim-"@, 0);
        &&& (result == TrashEntry::RecoverSharedMove <==> publication)
        &&& (result == TrashEntry::InspectPermit <==> permit && !publication)
        &&& (result == TrashEntry::Hold <==> held && (!legacy || matches_at(name, b".shared-"@, 0)))
        &&& (result == TrashEntry::Historical <==> held && legacy && !matches_at(name, b".shared-"@, 0))
        &&& (result == TrashEntry::Isolated <==> isolated && !publication && !permit && !held)
        &&& (result == TrashEntry::Ready <==> !publication && !permit && !held && !isolated)
    }

    pub open spec fn trash_entry_name_offset_rule(entry: TrashEntry, result: Option<usize>) -> bool {
        &&& (result == Some(0) <==> entry == TrashEntry::Ready)
        &&& (result == Some(1) <==> entry == TrashEntry::Historical)
        &&& (result == Some(9) <==> entry == TrashEntry::Isolated)
        &&& (result.is_none() <==> entry != TrashEntry::Ready && entry != TrashEntry::Historical
            && entry != TrashEntry::Isolated)
        &&& (result.is_some() ==> result.unwrap() <= 9
            && (result.unwrap() == 0 || result.unwrap() == 1 || result.unwrap() == 9))
    }

    pub open spec fn reclaim_permit_rule(entry: TrashEntry, saved: Option<&[u8]>, isolated: Seq<u8>, result: ReclaimPermit) -> bool {
        &&& (result == ReclaimPermit::Retain <==> saved.is_some() && entry == TrashEntry::Isolated
            && same_bytes(saved.unwrap()@, isolated))
        &&& (result == ReclaimPermit::AuthorizeThenIsolate <==> saved.is_none() && entry == TrashEntry::Ready)
        &&& (result == ReclaimPermit::Isolate <==> saved.is_none() && entry == TrashEntry::Historical)
        &&& (result == ReclaimPermit::AuthorizeIsolated <==> saved.is_none() && entry == TrashEntry::Isolated)
        &&& (result == ReclaimPermit::Refuse <==>
            (saved.is_some() && (entry != TrashEntry::Isolated || !same_bytes(saved.unwrap()@, isolated)))
            || (saved.is_none() && entry != TrashEntry::Ready && entry != TrashEntry::Historical
                && entry != TrashEntry::Isolated))
    }

    pub open spec fn saved_trash_name_rule(saved: Option<&[u8]>, name: Seq<u8>, result: bool) -> bool {
        result <==> saved.is_some() && same_bytes(saved.unwrap()@, name)
    }

    pub open spec fn isolated_trash_name_rule(name: Seq<u8>, result: bool) -> bool {
        result <==> matches_at(name, b"~reclaim-"@, 0)
            && (forall |i: int| 9 <= i < name.len() ==> #[trigger] name[i] != b'/')
    }

    pub open spec fn trash_permit_path_rule(observed: Seq<PathPart>, expected: Seq<PathPart>, result: bool) -> bool {
        result <==> observed.len() == expected.len()
            && path_window(observed, 0, expected, 0, observed.len() as int)
    }

    pub open spec fn trash_directory_identity_rule(directory: bool, observed: (u64, u64), expected: (u64, u64), result: bool) -> bool {
        result <==> directory && observed == expected
    }

    pub open spec fn trash_mount_identity_rule(observed: u64, expected: u64, result: bool) -> bool {
        result <==> observed == expected
    }

    pub open spec fn trash_hex_digit(digit: u8) -> bool {
        b'0' <= digit <= b'9' || b'a' <= digit <= b'f' || b'A' <= digit <= b'F'
    }

    pub open spec fn trash_digest_rule(digest: Seq<u8>, result: bool) -> bool {
        result <==> digest.len() == 64
            && (forall |i: int| 0 <= i < digest.len() ==> trash_hex_digit(#[trigger] digest[i]))
    }

    pub open spec fn trash_authority_rule(qualified: bool, legacy: bool, result: TrashAuthority) -> bool {
        &&& (result == TrashAuthority::Qualified <==> qualified)
        &&& (result == TrashAuthority::ObserveHistorical <==> !qualified && legacy)
        &&& (result == TrashAuthority::Refuse <==> !qualified && !legacy)
    }
    pub open spec fn workspace_trash_inventory_owner_rule(
        location: TrashInventoryLocation, recorded: Seq<u8>, expected: Seq<u8>, result: bool,
    ) -> bool {
        let path_bound = match location {
            TrashInventoryLocation::Temporary => true,
            TrashInventoryLocation::Canonical { observed, expected } =>
                observed@.len() == expected@.len()
                    && path_window(observed@, 0, expected@, 0, observed@.len() as int),
        };
        result <==> same_bytes(recorded, expected) && path_bound
    }

    pub open spec fn trash_permit_inspection_rule(saved: Option<&str>, result: TrashPermitInspection) -> bool {
        let valid = saved.is_some() && isolated_trash_name_rule(saved.unwrap().spec_bytes(), true);
        &&& (result is Keep <==> saved.is_none())
        &&& (result is Inspect <==> valid)
        &&& (result is Refuse <==> saved.is_some() && !valid)
        &&& match result {
            TrashPermitInspection::Inspect(name) => name@ == saved.unwrap()@,
            _ => true,
        }
    }

    pub open spec fn trash_permit_cleanup_rule(observed: IsolatedPathObservation, result: TrashPermitCleanup) -> bool {
        &&& (result == TrashPermitCleanup::Retain <==> observed == IsolatedPathObservation::Present)
        &&& (result == TrashPermitCleanup::Remove <==> observed == IsolatedPathObservation::Absent)
    }

    pub open spec fn trash_isolation_target_rule(entry: TrashEntry, result: TrashIsolationTarget) -> bool {
        &&& (result == TrashIsolationTarget::Existing <==> entry == TrashEntry::Isolated)
        &&& (result == TrashIsolationTarget::Derived <==> entry == TrashEntry::Ready || entry == TrashEntry::Historical)
        &&& (result == TrashIsolationTarget::Refuse <==> entry != TrashEntry::Isolated
            && entry != TrashEntry::Ready && entry != TrashEntry::Historical)
    }

    pub open spec fn trash_historical_source_rule<T>(observed: Option<T>, result: TrashHistoricalSource<T>) -> bool {
        &&& (result is Keep <==> observed.is_none())
        &&& (forall |parent: T| result == TrashHistoricalSource::SyncParent(parent) <==> observed == Some(parent))
    }

    pub open spec fn historical_parent_observed_rule<T>(parent: Option<T>, result: bool) -> bool {
        result <==> parent.is_some()
    }

    pub open spec fn reclaim_preparation_rule(permit: ReclaimPermit, result: Result<[ReclaimPreparation; 3], ()>) -> bool {
        use ReclaimPreparation::*;
        let plan = result.unwrap()@;
        &&& (result.is_err() <==> permit is Refuse)
        &&& (result.is_ok() ==> {
            &&& (plan[0] == AuthorizeOriginal <==> permit is AuthorizeThenIsolate || permit is AuthorizeIsolated)
            &&& (plan[1] == IsolateAndAuthorize <==> permit is AuthorizeThenIsolate || permit is Isolate)
            &&& (plan[2] == SavePermit <==> !(permit is Retain))
            &&& (plan[0] == Skip || plan[0] == AuthorizeOriginal)
            &&& (plan[1] == Skip || plan[1] == IsolateAndAuthorize)
            &&& (plan[2] == Skip || plan[2] == SavePermit)
        })
    }
    pub open spec fn trash_last_separator_rule(name: Seq<u8>, result: Option<usize>) -> bool {
        match result {
            None => forall |i: int| 0 <= i < name.len() ==> #[trigger] name[i] != b'-',
            Some(at) => at < name.len() && name[at as int] == b'-'
                && (forall |i: int| at < i < name.len() ==> #[trigger] name[i] != b'-'),
        }
    }

    pub open spec fn trash_log_operation_rule(name: Seq<u8>, result: usize) -> bool {
        let artifact = matches_at(name, b"~artifact-"@, 0);
        let workspace = matches_at(name, b"workspace-"@, 0) && name.len() >= 75
            && name[74] == b'-'
            && (forall |i: int| 10 <= i < 74 ==> #[trigger] name[i] != b'-');
        &&& (result == 10 <==> artifact)
        &&& (result == 75 <==> !artifact && workspace)
        &&& (result == 0 <==> !artifact && !workspace)
        &&& result <= name.len()
    }
    pub open spec fn trash_sweep_budget_rule(inspected: usize, maximum: usize, result: bool) -> bool {
        result <==> inspected < maximum
    }

    pub open spec fn trash_sweep_count_rule(reclaimed: usize, inspected: usize, removed: bool, result: usize) -> bool {
        &&& (removed ==> result == reclaimed + 1)
        &&& (!removed ==> result == reclaimed)
        &&& result <= inspected + 1
    }

    pub open spec fn trash_sweeper_shutdown_rule<E>(change: Result<(), E>, shutdown: bool, result: bool) -> bool {
        result <==> change.is_err() || shutdown
    }
    pub open spec fn trash_reclaim_effects_rule<P>(
        root: P, isolated: P, permit: P, identity: (u64, u64), mount: u64,
        result: [TrashReclaimEffect<P>; 5],
    ) -> bool {
        use TrashReclaimEffect::*;
        &&& result@[0] == SyncPermitParent(root)
        &&& result@[1] == ValidateTree(isolated, identity.0, mount)
        &&& result@[2] == RecheckEntry(isolated, identity.0, identity.1, mount)
        &&& result@[3] == RemoveTree(isolated)
        &&& result@[4] == RemovePermit(permit)
    }

    pub open spec fn trash_cleanup_component_rule(component: Option<&str>, result: Result<&str, ()>) -> bool {
        &&& (result.is_err() <==> component.is_none())
        &&& (result.is_ok() ==> component == Some(result.unwrap()))
    }
}
