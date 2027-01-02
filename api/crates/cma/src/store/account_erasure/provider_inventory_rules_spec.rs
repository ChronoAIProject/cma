verus! {

pub open spec fn provider_read_allowed_rule(missing_proof: bool, allowed: bool) -> bool {
    allowed <==> !missing_proof
}

pub open spec fn provider_key_prefix<'a>(observed: Seq<ProviderKeyMatch<'a>>, end: nat) -> Seq<&'a str>
    decreases end,
{
    if end == 0 {
        Seq::empty()
    } else {
        let previous = provider_key_prefix(observed, (end - 1) as nat);
        let row = observed[end - 1];
        if row.retained_operation || row.retained_key { previous.push(row.key) } else { previous }
    }
}

pub open spec fn provider_matching_keys_rule<'a>(observed: Seq<ProviderKeyMatch<'a>>, keys: Seq<&'a str>) -> bool {
    keys == provider_key_prefix(observed, observed.len())
}

}
