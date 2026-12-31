use cma_agent_manager::{
    funding_credentials, funding_emitter_conflicts, funding_producer_id, usage_api_path_valid,
    FundingCredentialPlan,
};
use vstd::prelude::*;

verus! {

pub fn check_funding_emitter(raw: Option<&str>) {
    let conflict = funding_emitter_conflicts(raw);
    let enabled = funding_emitter_conflicts(Some("true"));
    let padded = funding_emitter_conflicts(Some(" true"));
    let absent = funding_emitter_conflicts(None);
    proof {
        reveal_strlit("true");
        reveal_strlit(" true");
    }
    assert(conflict == (raw is Some && raw->0@ == "true"@) && enabled && !padded && !absent); // checks funding_emitter_rule as funding_emitter_rule with billing_config_client::check_funding_emitter in process_config_boundary::billing_configuration_preserves_credential_modes_and_paths
}

pub fn check_funding_credentials(id: Option<String>, secret: Option<String>) {
    let ghost input_id = id;
    let ghost input_secret = secret;
    let plan = funding_credentials(id, secret);
    let ghost output = plan;
    let empty = funding_credentials(Some("".to_owned()), None);
    let incomplete = funding_credentials(None, Some("secret_ref".to_owned()));
    let both = funding_credentials(Some("id_ref".to_owned()), Some("secret_ref".to_owned()));
    let ghost id_supplied = input_id is Some && input_id->0@.len() > 0;
    let ghost secret_supplied = input_secret is Some && input_secret->0@.len() > 0;
    let ghost expected = match output {
        FundingCredentialPlan::Reference => !id_supplied && !secret_supplied,
        FundingCredentialPlan::ClientCredentials { id, secret } =>
            id_supplied && secret_supplied && id@ == input_id->0@ && secret@ == input_secret->0@,
        FundingCredentialPlan::Incomplete => id_supplied != secret_supplied,
    };
    proof {
        reveal_strlit("");
        reveal_strlit("id_ref");
        reveal_strlit("secret_ref");
    }
    assert(expected); // checks funding_credentials_rule as funding_credentials_rule with billing_config_client::check_funding_credentials in process_config_boundary::billing_configuration_preserves_credential_modes_and_paths
    assert(empty is Reference && incomplete is Incomplete && both is ClientCredentials);
}

pub fn check_producer_id(raw: &str, canonical: &str, version: usize) {
    let valid = funding_producer_id(raw, canonical, version);
    let same = funding_producer_id("canonical", "canonical", 4);
    let wrong_version = funding_producer_id("canonical", "canonical", 5);
    assert(valid == (version == 4 && raw@ == canonical@)); // checks funding_producer_id_rule as funding_producer_id_rule with billing_config_client::check_producer_id in process_config_boundary::billing_configuration_preserves_credential_modes_and_paths
    assert(same && !wrong_version);
}

pub fn check_usage_api_path(path: &[u8]) {
    let valid = usage_api_path_valid(path);
    let minimum: &[u8] = &[47, 97, 112, 105, 47, 118, 49, 47];
    let good = usage_api_path_valid(minimum);
    let bad = usage_api_path_valid(&[47, 97, 112, 105, 47, 118, 50, 47]);
    let ghost n = path.len() as int;
    let ghost expected = n >= 8 && path@[n - 8] == 47 && path@[n - 7] == 97
        && path@[n - 6] == 112 && path@[n - 5] == 105 && path@[n - 4] == 47
        && path@[n - 3] == 118 && path@[n - 2] == 49 && path@[n - 1] == 47;
    proof {
        if expected {
            assert(path@.skip(n - 8) =~= seq![47u8, 97, 112, 105, 47, 118, 49, 47]);
        }
        assert(minimum@ =~= seq![47u8, 97, 112, 105, 47, 118, 49, 47]);
    }
    assert(valid == expected); // checks usage_api_path_rule as usage_api_path_rule with billing_config_client::check_usage_api_path in process_config_boundary::billing_configuration_preserves_credential_modes_and_paths
    assert(good && !bad);
}
}
