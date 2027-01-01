use cma_runtime_wire::agent_sandbox::model::dns_label_rule;
use cma_runtime_wire::home_volume::volume_identifier_rule;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn names_native_home(name: Seq<u8>, storage: Seq<u8>) -> bool {
    storage.len() == name.len() + 5
        && storage.take(5) =~= seq![b'h', b'o', b'm', b'e', b'-']
        && forall |i: int| 0 <= i < name.len() ==> #[trigger] name[i] == storage[i + 5]
}

pub open spec fn home_storage_reference_rule(
    assigned: Option<&[u8]>, storage: &[u8], result: bool,
) -> bool {
    result == match assigned {
        None => false,
        Some(name) => names_native_home(name@, storage@),
    }
}

pub open spec fn assigned_sandbox_rule(name: Option<&str>, assigned: Option<&str>) -> bool {
    match name {
        None => assigned is None,
        Some(name) => if dns_label_rule(encode_utf8(name@)) { assigned == Some(name) } else { assigned is None },
    }
}

pub open spec fn receipt_names_allocation<H>(
    receipt: HomeReceiptIdentity<'_>, allocation: HomeAllocation<'_, H>,
) -> bool {
    &&& receipt.volume_id@ == allocation.volume_id@
    &&& receipt.request_sha256@ == allocation.request_sha256@
    &&& volume_identifier_rule(receipt.storage_reference)
    &&& volume_identifier_rule(receipt.storage_generation)
}

pub open spec fn native_receipt_result<H>(
    receipt: HomeReceiptIdentity<'_>, native: NativeHomeIdentity<'_, H>, same_home: bool,
) -> Result<(), HomeReceiptRefusal> {
    let assigned = native.sandbox_name is Some && dns_label_rule(encode_utf8(native.sandbox_name->0@));
    if !same_home || native.pvc_uid@ != receipt.storage_generation@ {
        Err(HomeReceiptRefusal::Authority)
    } else if !assigned {
        Err(HomeReceiptRefusal::Unassigned)
    } else if !names_native_home(encode_utf8(native.sandbox_name->0@), encode_utf8(receipt.storage_reference@)) {
        Err(HomeReceiptRefusal::Authority)
    } else {
        Ok(())
    }
}

/// Only a named allocation with a native claim and native layout compares Home requests.
#[verifier::prophetic]
pub open spec fn home_receipt_has_one_answer<H, F: FnOnce(H, H) -> bool>(
    receipt: HomeReceiptIdentity<'_>, allocation: HomeAllocation<'_, H>,
    native: Option<NativeHomeIdentity<'_, H>>, same_home: F,
) -> bool {
    (receipt_names_allocation(receipt, allocation) && allocation.native && native is Some) ==> {
        let question = (native->0.home, allocation.request);
        &&& same_home.requires(question)
        &&& (same_home.ensures(question, true) || same_home.ensures(question, false))
        &&& !(same_home.ensures(question, true) && same_home.ensures(question, false))
    }
}

#[verifier::prophetic]
pub open spec fn home_receipt_rule<H, F: FnOnce(H, H) -> bool>(
    receipt: HomeReceiptIdentity<'_>, allocation: HomeAllocation<'_, H>,
    native: Option<NativeHomeIdentity<'_, H>>, same_home: F, result: Result<(), HomeReceiptRefusal>,
) -> bool {
    if !receipt_names_allocation(receipt, allocation) {
        result == Err::<(), HomeReceiptRefusal>(HomeReceiptRefusal::Allocation)
    } else {
        match native {
            None => result == if allocation.native { Err(HomeReceiptRefusal::MissingAuthority) } else { Ok(()) },
            Some(native) => if allocation.native {
                exists|same: bool| #[trigger] same_home.ensures((native.home, allocation.request), same)
                    && result == native_receipt_result(receipt, native, same)
            } else {
                result == Err::<(), HomeReceiptRefusal>(HomeReceiptRefusal::LegacyAuthority)
            },
        }
    }
}

pub open spec fn raw_receipt_inputs_rule<D, R>(digest: &str, inputs: (ExpectedHomeDigest<'_, D>, Option<R>)) -> bool {
    inputs.0 == ExpectedHomeDigest::Supplied(digest) && inputs.1 is None
}

#[verifier::prophetic]
pub open spec fn receipt_digest_matches<D: FnOnce() -> String>(
    receipt: HomeReceiptIdentity<'_>, digest: ExpectedHomeDigest<'_, D>, matches: bool,
) -> bool {
    match digest {
        ExpectedHomeDigest::Supplied(expected) => matches == (receipt.request_sha256@ == expected@),
        ExpectedHomeDigest::Deferred(read) => exists|expected: String| #[trigger] read.ensures((), expected)
            && matches == (receipt.request_sha256@ == expected@),
    }
}

#[verifier::prophetic]
pub open spec fn observed_receipt_has_one_answer<H, E, D, F, R>(
    receipt: HomeReceiptIdentity<'_>, requested: H, volume_id: &str, native_layout: bool,
    native: Option<NativeHomeIdentity<'_, H>>, digest: ExpectedHomeDigest<'_, D>,
    same_home: F, reference: Option<R>,
) -> bool
where D: FnOnce() -> String, F: FnOnce(H, H) -> bool, R: FnOnce() -> Result<String, E>,
{
    receipt.volume_id@ == volume_id@ ==> {
        &&& match digest {
            ExpectedHomeDigest::Supplied(_) => true,
            ExpectedHomeDigest::Deferred(read) => {
                &&& read.requires(())
                &&& exists|answer: String| #[trigger] read.ensures((), answer)
                &&& forall|first: String, second: String|
                    #[trigger] read.ensures((), first) && #[trigger] read.ensures((), second) ==> first@ == second@
            },
        }
        &&& (receipt_digest_matches(receipt, digest, true)
            && volume_identifier_rule(receipt.storage_reference)
            && volume_identifier_rule(receipt.storage_generation)
            && native_layout && native is Some ==> {
            let observation = native->0;
            let question = (observation.home, requested);
            &&& same_home.requires(question)
            &&& (same_home.ensures(question, true) || same_home.ensures(question, false))
            &&& !(same_home.ensures(question, true) && same_home.ensures(question, false))
            &&& (same_home.ensures(question, true) && observation.pvc_uid@ == receipt.storage_generation@
                && reference is Some ==> {
                let read = reference->0;
                &&& read.requires(())
                &&& exists|answer: Result<String, E>| #[trigger] read.ensures((), answer)
                &&& forall|first: Result<String, E>, second: Result<String, E>|
                    #[trigger] read.ensures((), first) && #[trigger] read.ensures((), second)
                        ==> home_reference_answers_agree(first, second)
            })
        })
    }
}

pub open spec fn home_reference_answers_agree<E>(first: Result<String, E>, second: Result<String, E>) -> bool {
    match (first, second) {
        (Ok(first), Ok(second)) => first@ == second@,
        (Err(first), Err(second)) => first == second,
        _ => false,
    }
}

pub open spec fn checked_home_receipt<E>(
    result: Result<(), HomeReceiptRefusal>,
) -> Result<(), HomeReceiptCheckError<E>> {
    match result {
        Ok(()) => Ok(()),
        Err(refusal) => Err(HomeReceiptCheckError::Refused(refusal)),
    }
}

#[verifier::prophetic]
pub open spec fn observed_receipt_rule<H, E, D, F, R>(
    receipt: HomeReceiptIdentity<'_>, requested: H, volume_id: &str, native_layout: bool,
    native: Option<NativeHomeIdentity<'_, H>>, digest: ExpectedHomeDigest<'_, D>,
    same_home: F, reference: Option<R>, result: Result<(), HomeReceiptCheckError<E>>,
) -> bool
where D: FnOnce() -> String, F: FnOnce(H, H) -> bool, R: FnOnce() -> Result<String, E>,
{
    if receipt.volume_id@ != volume_id@
        || !volume_identifier_rule(receipt.storage_reference)
        || !volume_identifier_rule(receipt.storage_generation)
        || receipt_digest_matches(receipt, digest, false)
    {
        result == checked_home_receipt(Err(HomeReceiptRefusal::Allocation))
    } else {
        match (native_layout, native) {
            (false, None) => result == Ok(()),
            (false, Some(_)) => result == checked_home_receipt(Err(HomeReceiptRefusal::LegacyAuthority)),
            (true, None) => result == checked_home_receipt(Err(HomeReceiptRefusal::MissingAuthority)),
            (true, Some(observation)) => {
                let question = (observation.home, requested);
                match reference {
                    None => exists|same: bool| #[trigger] same_home.ensures(question, same)
                        && result == checked_home_receipt(native_receipt_result(receipt, observation, same)),
                    Some(read) => if same_home.ensures(question, false)
                        || observation.pvc_uid@ != receipt.storage_generation@
                    {
                        result == checked_home_receipt(Err(HomeReceiptRefusal::Authority))
                    } else {
                        &&& same_home.ensures(question, true)
                        &&& exists|answer: Result<String, E>| #[trigger] read.ensures((), answer)
                            && result == match answer {
                                Ok(observed) => if observed@ == receipt.storage_reference@ {
                                    Ok(())
                                } else {
                                    checked_home_receipt(Err(HomeReceiptRefusal::Authority))
                                },
                                Err(error) => Err(HomeReceiptCheckError::Provider(error)),
                            }
                    },
                }
            },
        }
    }
}

}
