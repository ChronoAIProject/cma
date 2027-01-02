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


pub open spec fn home_receipt_refusal_detail_result(refusal: HomeReceiptRefusal, detail: &str) -> bool {
    detail@ == match refusal {
        HomeReceiptRefusal::Allocation => "home storage receipt does not match its allocation"@,
        HomeReceiptRefusal::MissingAuthority => "native home authority is missing"@,
        HomeReceiptRefusal::Authority => "native home authority does not match its allocation"@,
        HomeReceiptRefusal::Unassigned => "native home has no assigned Sandbox"@,
        HomeReceiptRefusal::LegacyAuthority => "legacy home cannot change controller ownership mode"@,
    }
}

}
