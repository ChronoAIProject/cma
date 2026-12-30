verus! {

pub open spec fn configured_text(value: Option<String>) -> bool {
    value is Some && value->0@.len() > 0
}

pub open spec fn bot_father_plan_rule(binding: Option<String>, username: Option<String>, plan: BotFatherPlan) -> bool {
    let absent = !configured_text(binding) && !configured_text(username);
    let valid = configured_text(binding) && configured_text(username)
        && crate::process_config_decision::process_token_rule(
            TokenKind::BotFatherBinding, vstd::utf8::encode_utf8(binding->0@), true,
        )
        && crate::process_config_decision::process_token_rule(
            TokenKind::TelegramUsername, vstd::utf8::encode_utf8(username->0@), true,
        );
    match plan {
        BotFatherPlan::Disabled => absent,
        BotFatherPlan::Configure { binding: selected_binding, username: selected_username } =>
            valid && selected_binding@ == binding->0@ && selected_username@ == username->0@,
        BotFatherPlan::Invalid => !absent && !valid,
    }
}

pub open spec fn public_owner_limit_rule(
    raw: Option<&str>, enabled: bool, selected: Option<Option<u16>>,
) -> bool {
    let allowed = raw is None || {
        let bytes = vstd::utf8::encode_utf8(raw->0@);
        let value = crate::scalar_config_decision::unsigned_value(bytes, 0, bytes.len() as int);
        bytes.len() > 0 && crate::scalar_config_decision::unsigned_digits(bytes, 0)
            && 1 <= value <= 65_535
    };
    let value = if raw is None { 2 } else {
        let bytes = vstd::utf8::encode_utf8(raw->0@);
        crate::scalar_config_decision::unsigned_value(bytes, 0, bytes.len() as int)
    };
    match selected {
        None => !allowed,
        Some(None) => allowed && !enabled,
        Some(Some(limit)) => allowed && enabled && limit as int == value,
    }
}
}
