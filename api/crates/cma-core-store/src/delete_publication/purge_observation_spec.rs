use super::delete_purge_result;

verus! {

pub open spec fn purge_home_source_result<'a, P, B, H>(
    provenance: Option<P>, binding: Option<B>, home: Option<&'a H>, source: Option<&'a H>,
) -> bool {
    &&& (source is Some ==> provenance is Some && binding is Some && source == home)
    &&& (provenance is Some && binding is Some ==> source == home)
}

pub open spec fn purge_observed_receipt_result<'a, E>(
    authority: PurgeAuthority<'a>, home: Option<Result<&'a str, E>>, request: PurgeRequest,
    receipt: PurgeReceipt, allowed: bool,
) -> bool {
    let identity = match home {
        Some(Ok(identity)) => Some(identity),
        _ => None,
    };
    delete_purge_result(PurgeAuthority { home: identity, ..authority }, request, receipt, allowed)
}

}
