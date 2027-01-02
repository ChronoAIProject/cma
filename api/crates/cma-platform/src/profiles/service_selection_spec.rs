use vstd::utf8::encode_utf8;

verus! {

pub open spec fn credential_service_rule(
    id: &str, source: ServiceSource, managed_access: bool, managed: &str,
    legacy_managed: &str, subscription: &str, result: bool,
) -> bool {
    let integration = (source is Selected || source is Baseline)
        && id@ != managed@ && id@ != legacy_managed@ && id@ != subscription@;
    result <==> integration || (managed_access && id@ == managed@)
}

pub open spec fn valid_service_name(name: String) -> bool {
    &&& encode_utf8(name@).len() <= 256
    &&& exists |j: int| 0 <= j < name@.len() && !(#[trigger] name@[j]).is_whitespace()
    &&& forall |j: int| 0 <= j < name@.len() ==> !crate::rules::catalogue_control(#[trigger] name@[j])
}

pub open spec fn service_prefix<'a>(
    requested: Seq<String>, baseline: Seq<&'a str>, legacy: bool, n: nat,
) -> Seq<Seq<char>>
    decreases n,
{
    if n == 0 {
        if legacy { seq![] } else { baseline.map_values(|s: &str| s@) }
    } else {
        let previous = service_prefix(requested, baseline, legacy, (n - 1) as nat);
        let name = requested[n - 1]@;
        let seen = previous.contains(name);
        if legacy || !seen { previous.push(name) } else { previous }
    }
}

proof fn service_membership(values: Seq<&str>, name: &str)
    ensures
        (exists |j: int| 0 <= j < values.len() && (#[trigger] values[j])@ == name@)
            <==> values.map_values(|s: &str| s@).contains(name@),
{
    let texts = values.map_values(|s: &str| s@);
    if texts.contains(name@) {
        let k = choose |k: int| 0 <= k < texts.len() && texts[k] == name@;
        assert(values[k]@ == name@);
    }
    if exists |j: int| 0 <= j < values.len() && (#[trigger] values[j])@ == name@ {
        let k = choose |k: int| 0 <= k < values.len() && (#[trigger] values[k])@ == name@;
        assert(texts[k] == name@);
    }
}

pub open spec fn inline_services_rule(
    requested: &[String], baseline: &[&str], legacy: bool, result: Result<Vec<&str>, ServiceRefusal>,
) -> bool {
    let count = requested@.len();
    let valid = forall |j: int| 0 <= j < count ==> valid_service_name(#[trigger] requested@[j]);
    match result {
        Err(ServiceRefusal::TooMany) => count > 64,
        Err(ServiceRefusal::InvalidName) => count <= 64 && !valid,
        Ok(names) => count <= 64 && valid
            && names@.map_values(|s: &str| s@) == service_prefix(requested@, baseline@, legacy, count),
    }
}

}
