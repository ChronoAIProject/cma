verus! {

pub open spec fn permits_dash(kind: TokenKind) -> bool {
    matches!(kind, TokenKind::CredentialReference | TokenKind::UsagePlan)
}

pub open spec fn process_token_byte(byte: u8, allow_dash: bool) -> bool {
    48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 95
        || (allow_dash && byte == 45)
}

pub open spec fn process_token_bounds(kind: TokenKind, token: Seq<u8>) -> bool {
    match kind {
        TokenKind::AdmissionAgent => 5 <= token.len() <= 128 && token.take(4) =~= seq![97u8, 103, 116, 95],
        TokenKind::BotFatherBinding => 4 <= token.len() <= 128 && token.take(4) =~= seq![98u8, 110, 100, 95],
        TokenKind::TelegramUsername => 5 <= token.len() <= 32,
        TokenKind::CredentialReference => 1 <= token.len() <= 128,
        TokenKind::UsagePlan => token.len() <= 128,
    }
}

pub open spec fn process_token_rule(kind: TokenKind, token: Seq<u8>, valid: bool) -> bool {
    valid == (process_token_bounds(kind, token)
        && forall|i: int| 0 <= i < token.len() ==> process_token_byte(#[trigger] token[i], permits_dash(kind)))
}

pub open spec fn admission_cohort_count_rule(count: usize, valid: bool) -> bool {
    valid <==> count <= 16
}

pub open spec fn gateway_alias_count_rule(count: usize, valid: bool) -> bool {
    valid <==> count <= 8
}

pub open spec fn staging_environment_rule(environment: Option<&str>, enabled: bool) -> bool {
    enabled == (environment is Some && environment->0@ == "staging"@)
}

pub open spec fn http_connection_age_rule(raw: Seq<u8>, seconds: Option<u64>) -> bool {
    let value = crate::scalar_config_decision::unsigned_value(raw, 0, raw.len() as int);
    let admitted = raw.len() > 0 && raw[0] != 48
        && crate::scalar_config_decision::unsigned_digits(raw, 0)
        && 30 <= value <= 86_400;
    match seconds {
        Some(seconds) => admitted && seconds as int == value,
        None => !admitted,
    }
}

pub open spec fn repository_image_key_rule(
    key: &str, public: Option<&str>, managed: Option<&str>, value: Option<&str>,
) -> bool {
    (key@ == "CHRONO_PUBLIC_REPOSITORY_VERIFIED_RUNTIME_IMAGES"@ ==> value == public)
        && (key@ == "CHRONO_GITHUB_REPOSITORY_RUNTIME_IMAGES"@ ==> value == managed)
        && (key@ != "CHRONO_PUBLIC_REPOSITORY_VERIFIED_RUNTIME_IMAGES"@
            && key@ != "CHRONO_GITHUB_REPOSITORY_RUNTIME_IMAGES"@ ==> value.is_none())
}

pub open spec fn provider_relay_match_rule(
    source: &str, endpoint: &str, bindings: Seq<String>, binding: &str, applies: bool,
) -> bool {
    applies == (source@ == endpoint@ && exists|i: int| 0 <= i < bindings.len()
        && (#[trigger] bindings[i])@ == binding@)
}
}
