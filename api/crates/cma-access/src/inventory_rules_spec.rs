use crate::rules::inventory_subject_result;

verus! {

#[verifier::prophetic]
pub open spec fn inventory_checks_accepted<'a, T, E, F: Fn(usize, &'a T) -> Result<(), E>>(
    pairs: &'a [T], check: F, prefix: int,
) -> bool {
    forall |i: usize| (i as int) < prefix ==> #[trigger] check.ensures((i, &pairs@[i as int]), Ok(()))
}

/// A check is reached only while every earlier pair has been accepted.
#[verifier::prophetic]
pub open spec fn inventory_checks_answer_once<'a, T, E, F: Fn(usize, &'a T) -> Result<(), E>>(
    pairs: &'a [T], check: F,
) -> bool {
    forall |i: usize| i < pairs@.len() && #[trigger] inventory_checks_accepted(pairs, check, i as int)
        ==> {
            let args = (i, &pairs@[i as int]);
            &&& check.requires(args)
            &&& forall |one: Result<(), E>, other: Result<(), E>|
                #[trigger] check.ensures(args, one) && #[trigger] check.ensures(args, other)
                    ==> one == other
        }
}

#[verifier::prophetic]
pub open spec fn ordered_inventory_checks<'a, T, E, F: Fn(usize, &'a T) -> Result<(), E>>(
    pairs: &'a [T], check: F, out: Result<(), E>,
) -> bool {
    match out {
        Ok(()) => inventory_checks_accepted(pairs, check, pairs@.len() as int),
        Err(error) => exists |first: usize| first < pairs@.len()
            && #[trigger] check.ensures((first, &pairs@[first as int]), Err(error))
            && inventory_checks_accepted(pairs, check, first as int),
    }
}

pub open spec fn all_inventory_ids_valid(ids: Seq<&str>, prefix: int) -> bool {
    forall |i: int| 0 <= i < prefix ==> inventory_subject_result(#[trigger] ids[i], true)
}

pub open spec fn inventory_lookup_source(explicit: Option<&str>, out: bool) -> bool {
    out <==> explicit.is_none()
}

pub open spec fn inventory_subjects_result(
    explicit: Option<&str>, discovered: Seq<&str>,
    out: Result<Vec<&str>, MembershipError>,
) -> bool {
    match explicit {
        Some(id) => if inventory_subject_result(id, true) {
            out.is_ok() && out->Ok_0@ =~= seq![id]
        } else {
            out == Err(MembershipError::InvalidEvidence)
        },
        None => if discovered.len() > 128 {
            out == Err(MembershipError::Unavailable)
        } else if all_inventory_ids_valid(discovered, discovered.len() as int) {
            out.is_ok() && out->Ok_0@ =~= discovered
        } else {
            out == Err(MembershipError::InvalidEvidence)
        },
    }
}

pub open spec fn inventory_provider_intersection(
    providers: Seq<Vec<Capability>>, prefix: int, capability: Capability,
) -> bool {
    forall |i: int| 0 <= i < prefix ==> (#[trigger] providers[i])@.contains(capability)
}

pub open spec fn inventory_grant_result(
    providers: Seq<Vec<Capability>>, capability: Capability, out: bool,
) -> bool {
    out == inventory_provider_intersection(providers, providers.len() as int, capability)
}

pub open spec fn inventory_grants_prefix(
    requested: Seq<Capability>, providers: Seq<Vec<Capability>>, retained: Seq<Capability>,
) -> bool {
    forall |capability: Capability| #[trigger] retained.contains(capability) <==>
        requested.contains(capability)
            && inventory_provider_intersection(providers, providers.len() as int, capability)
}

pub open spec fn inventory_grants_result(
    requested: Seq<Capability>, providers: Seq<Vec<Capability>>, retained: Seq<Capability>,
) -> bool {
    inventory_grants_prefix(requested, providers, retained)
}

}
