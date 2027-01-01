use cma_agent_manager::{
    admission_cohort_count_valid, gateway_alias_count_valid, http_connection_age, process_token_valid,
    provider_relay_applies, repository_image_value, staging_environment, unsigned_value,
    https_endpoint_valid, oauth_resource_endpoint_valid, EndpointParts, TokenKind,
    select_startup_schema_mode, config::startup_schema::StartupSchemaMode,
};
use vstd::prelude::*;

verus! {

pub fn check_process_token(kind: TokenKind, token: &[u8]) {
    let valid = process_token_valid(kind, token);
    let username: &[u8] = &[65, 95, 97, 48, 57];
    let accepted = process_token_valid(TokenKind::TelegramUsername, username);
    let rejected = process_token_valid(TokenKind::TelegramUsername, &[65, 95, 97, 48]);
    let binding = process_token_valid(TokenKind::BotFatherBinding, &[98, 110, 100, 95]);
    let agent = process_token_valid(TokenKind::AdmissionAgent, &[97, 103, 116, 95]);

    let ghost format_ok = match kind {
        TokenKind::AdmissionAgent => 5 <= token.len() <= 128
            && token@[0] == 97 && token@[1] == 103 && token@[2] == 116 && token@[3] == 95,
        TokenKind::BotFatherBinding => 4 <= token.len() <= 128
            && token@[0] == 98 && token@[1] == 110 && token@[2] == 100 && token@[3] == 95,
        TokenKind::TelegramUsername => 5 <= token.len() <= 32,
        TokenKind::CredentialReference => 1 <= token.len() <= 128,
        TokenKind::UsagePlan => token.len() <= 128,
    };
    let ghost dash = matches!(kind, TokenKind::CredentialReference | TokenKind::UsagePlan);
    let ghost alphabet_ok = forall|i: int| 0 <= i < token.len() ==> {
        let byte = #[trigger] token@[i];
        48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 95 || (dash && byte == 45)
    };
    proof {
        if token.len() >= 4 {
            if token@[0] == 97 && token@[1] == 103 && token@[2] == 116 && token@[3] == 95 {
                assert(token@.take(4) =~= seq![97u8, 103, 116, 95]);
            }
            if token@[0] == 98 && token@[1] == 110 && token@[2] == 100 && token@[3] == 95 {
                assert(token@.take(4) =~= seq![98u8, 110, 100, 95]);
            }
        }
    }
    assert(valid == (format_ok && alphabet_ok)); // checks process_token_rule as process_token_rule with process_config_client::check_process_token in process_config_boundary::process_tokens_keep_their_setting_specific_grammar
    proof {
        assert forall|i: int| 0 <= i < username.len() implies
            48 <= #[trigger] username@[i] <= 57 || 65 <= username@[i] <= 90
                || 97 <= username@[i] <= 122 || username@[i] == 95 by {
            assert(username@[i] == seq![65u8, 95, 97, 48, 57][i]);
        }
    }
    assert(accepted && !rejected && binding && !agent);
}

pub fn check_admission_count(count: usize) {
    let accepted = admission_cohort_count_valid(count);
    let maximum = admission_cohort_count_valid(16);
    let excess = admission_cohort_count_valid(17);
    assert(accepted == (count <= 16)); // checks admission_cohort_count_rule as admission_cohort_count_rule with process_config_client::check_admission_count in process_config_boundary::process_tokens_keep_their_setting_specific_grammar
    assert(maximum && !excess);
}

pub fn check_gateway_count(count: usize) {
    let accepted = gateway_alias_count_valid(count);
    let maximum = gateway_alias_count_valid(8);
    let excess = gateway_alias_count_valid(9);
    assert(accepted == (count <= 8)); // checks gateway_alias_count_rule as gateway_alias_count_rule with process_config_client::check_gateway_count in process_config_boundary::gateway_and_relay_keep_exact_route_policies
    assert(maximum && !excess);
}

pub fn check_staging(environment: Option<&str>) {
    let enabled = staging_environment(environment);
    let staging = staging_environment(Some("staging"));
    let uppercase = staging_environment(Some("Staging"));
    let absent = staging_environment(None);
    proof {
        reveal_strlit("staging");
        reveal_strlit("Staging");
    }
    let ghost expected = match environment {
        Some(name) => name@ == "staging"@,
        None => false,
    };
    assert(enabled == expected); // checks staging_environment_rule as staging_environment_rule with process_config_client::check_staging in process_config_boundary::staging_settings_keep_the_exact_environment_and_id_order
    assert(staging && !uppercase && !absent);
}

pub fn check_connection_age(raw: &[u8]) {
    let actual = http_connection_age(raw);
    let min: &[u8] = &[51, 48];
    let maximum: &[u8] = &[56, 54, 52, 48, 48];
    let first = http_connection_age(min);
    let last = http_connection_age(maximum);
    let padded = http_connection_age(&[48, 51, 48]);
    let plus = http_connection_age(&[43, 51, 48]);
    let ghost n = unsigned_value(raw@, 0, raw.len() as int);
    let ghost admissible = raw.len() > 0 && raw@[0] != 48
        && (forall|i: int| 0 <= i < raw.len() ==> 48 <= #[trigger] raw@[i] <= 57)
        && 30 <= n <= 86_400;
    let ghost exact = match actual {
        Some(value) => admissible && value as int == n,
        None => !admissible,
    };
    assert(exact); // checks http_connection_age_rule as http_connection_age_rule with process_config_client::check_connection_age in process_config_boundary::connection_age_uses_the_old_canonical_decimal_bounds
    proof {
        reveal_with_fuel(unsigned_value, 6);
        assert forall|i: int| 0 <= i < min.len() implies 48 <= #[trigger] min@[i] <= 57 by {
            assert(min@[i] == seq![51u8, 48][i]);
        }
        assert forall|i: int| 0 <= i < maximum.len() implies 48 <= #[trigger] maximum@[i] <= 57 by {
            assert(maximum@[i] == seq![56u8, 54, 52, 48, 48][i]);
        }
        assert(unsigned_value(min@, 0, 2) == 30);
        assert(unsigned_value(maximum@, 0, 5) == 86_400);
    }
    assert(first == Some(30) && last == Some(86_400) && padded.is_none() && plus.is_none());
}

pub fn check_repository_keys(key: &str, public: Option<&str>, managed: Option<&str>) {
    let actual = repository_image_value(key, public, managed);
    let found = repository_image_value("CHRONO_PUBLIC_REPOSITORY_VERIFIED_RUNTIME_IMAGES", Some("public"), Some("managed"));
    let other = repository_image_value("OTHER", Some("public"), Some("managed"));
    proof {
        reveal_strlit("CHRONO_PUBLIC_REPOSITORY_VERIFIED_RUNTIME_IMAGES");
        reveal_strlit("CHRONO_GITHUB_REPOSITORY_RUNTIME_IMAGES");
        reveal_strlit("OTHER");
        reveal_strlit("public");
    }
    let ghost expected = if key@ == "CHRONO_PUBLIC_REPOSITORY_VERIFIED_RUNTIME_IMAGES"@ {
        public
    } else if key@ == "CHRONO_GITHUB_REPOSITORY_RUNTIME_IMAGES"@ {
        managed
    } else {
        None
    };
    assert(actual == expected); // checks repository_image_key_rule as repository_image_key_rule with process_config_client::check_repository_keys in process_config_boundary::repository_bundle_defers_to_the_exact_standalone_key
    assert(found == Some("public") && other.is_none());
}

pub fn check_provider_match(source: &str, endpoint: &str, bindings: &[String], binding: &str) {
    let actual = provider_relay_applies(source, endpoint, bindings, binding);
    let one = ["bnd_one".to_owned()];
    let good = provider_relay_applies("origin", "origin", &one, "bnd_one");
    let wrong = provider_relay_applies("origin", "other", &one, "bnd_one");
    proof {
        reveal_strlit("origin");
        reveal_strlit("other");
        reveal_strlit("bnd_one");
    }
    let ghost expected = source@ == endpoint@ && exists|i: int| 0 <= i < bindings.len()
        && (#[trigger] bindings@[i])@ == binding@;
    assert(actual == expected); // checks provider_relay_match_rule as provider_relay_match_rule with process_config_client::check_provider_match in process_config_boundary::gateway_and_relay_keep_exact_route_policies
    assert(good && !wrong);
}

pub fn check_https_endpoint(parts: &EndpointParts<'_>) {
    let accepted = https_endpoint_valid(parts);
    let mut sample = EndpointParts {
        scheme: "https", host: Some("example.org"), username: "",
        password_present: false, query_present: false, fragment_present: false,
    };
    let clean = https_endpoint_valid(&sample);
    sample.password_present = true;
    let credentials = https_endpoint_valid(&sample);
    proof {
        reveal_strlit("");
        reveal_strlit("https");
    }
    let ghost expected = parts.scheme@ == "https"@ && parts.host.is_some()
        && parts.username@.len() == 0 && !parts.password_present
        && !parts.query_present && !parts.fragment_present;
    assert(accepted == expected); // checks process_https_endpoint_rule as process_https_endpoint_rule with process_config_client::check_https_endpoint in process_config_boundary::endpoint_settings_require_their_existing_destinations
    assert(clean && !credentials);
}

pub fn check_oauth_endpoint(parts: &EndpointParts<'_>) {
    let accepted = oauth_resource_endpoint_valid(parts);
    let mut sample = EndpointParts {
        scheme: "http", host: Some("127.0.0.1"), username: "",
        password_present: false, query_present: false, fragment_present: false,
    };
    let loopback = oauth_resource_endpoint_valid(&sample);
    sample.host = Some("[::1]");
    let ipv6 = oauth_resource_endpoint_valid(&sample);
    sample.host = Some("localhost");
    let local = oauth_resource_endpoint_valid(&sample);
    proof {
        reveal_strlit("");
        reveal_strlit("http");
        reveal_strlit("https");
        reveal_strlit("127.0.0.1");
        reveal_strlit("localhost");
        reveal_strlit("[::1]");
    }
    let ghost allowed_host = match parts.host {
        Some(host) => parts.scheme@ == "https"@ || (parts.scheme@ == "http"@
            && (host@ == "localhost"@ || host@ == "127.0.0.1"@)),
        None => false,
    };
    let ghost expected = allowed_host && parts.username@.len() == 0
        && !parts.password_present && !parts.query_present && !parts.fragment_present;
    assert(accepted == expected); // checks oauth_resource_endpoint_rule as oauth_resource_endpoint_rule with process_config_client::check_oauth_endpoint in process_config_boundary::endpoint_settings_require_their_existing_destinations
    assert(loopback && local && !ipv6);
}

pub fn check_startup_schema_mode(selected: bool) {
    let mode = select_startup_schema_mode(selected);
    let inactive = select_startup_schema_mode(false);
    let active = select_startup_schema_mode(true);
    assert((mode is Enforce) == selected); // checks startup_schema_mode_rule as startup_schema_mode_rule with process_config_client::check_startup_schema_mode in process_config_boundary::schema_enforcement_is_strict_and_defaults_to_observation
    assert(inactive is Observe && active is Enforce);
}

pub fn check_startup_schema_label(mode: StartupSchemaMode) {
    let label = mode.label();
    let observe = StartupSchemaMode::Observe.label();
    let enforce = StartupSchemaMode::Enforce.label();
    let ghost expected = if mode is Observe { "observe"@ } else { "enforce"@ };
    assert(label@ == expected); // checks startup_schema_label_rule as startup_schema_label_rule with process_config_client::check_startup_schema_label in process_config_boundary::schema_enforcement_is_strict_and_defaults_to_observation
    assert(observe@ == "observe"@ && enforce@ == "enforce"@);
}
}
