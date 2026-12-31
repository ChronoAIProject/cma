verus! {

pub open spec fn relay_accepts_prefix_rule(observed: Seq<u8>, marker: Seq<u8>, result: bool) -> bool {
    result <==> observed.len() > 0 && observed.len() <= marker.len()
        && forall |i: int| 0 <= i < observed.len() ==> #[trigger] observed[i] == marker[i]
}

pub open spec fn relay_success_status_rule(status: Option<&str>, result: bool) -> bool {
    result <==> status.is_some() && status.unwrap()@ == "Success"@
}

pub open spec fn relay_uses_legacy_rule(failure: RelayReadinessFailure, result: bool) -> bool {
    result <==> failure is Unreadable
}

}
