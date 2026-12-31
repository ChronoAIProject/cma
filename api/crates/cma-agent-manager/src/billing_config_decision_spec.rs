verus! {

pub open spec fn funding_emitter_rule(raw: Option<&str>, conflict: bool) -> bool {
    conflict == match raw {
        None => false,
        Some(text) => text@ == "true"@,
    }
}

pub open spec fn funding_credentials_rule(
    id: Option<String>, secret: Option<String>, plan: FundingCredentialPlan,
) -> bool {
    let supplied_id = id is Some && id->0@.len() > 0;
    let supplied_secret = secret is Some && secret->0@.len() > 0;
    match plan {
        FundingCredentialPlan::Reference => !supplied_id && !supplied_secret,
        FundingCredentialPlan::ClientCredentials { id: chosen_id, secret: chosen_secret } =>
            supplied_id && supplied_secret && chosen_id@ == id->0@ && chosen_secret@ == secret->0@,
        FundingCredentialPlan::Incomplete => supplied_id != supplied_secret,
    }
}

pub open spec fn funding_producer_id_rule(raw: &str, canonical: &str, version: usize, valid: bool) -> bool {
    valid == (version == 4 && raw@ == canonical@)
}

pub open spec fn usage_api_path_rule(path: Seq<u8>, valid: bool) -> bool {
    valid == (path.len() >= 8 && path.skip(path.len() as int - 8) =~= seq![47u8, 97, 112, 105, 47, 118, 49, 47])
}
}
