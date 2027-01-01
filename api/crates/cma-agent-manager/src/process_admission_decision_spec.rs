verus! {

use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8;

pub open spec fn comma_count(bytes: Seq<u8>) -> nat
    decreases bytes.len(),
{
    if bytes.len() == 0 { 0 } else {
        comma_count(bytes.drop_first()) + if bytes[0] == 44 { 1nat } else { 0nat }
    }
}

pub open spec fn comma_terminated(entries: Seq<&str>) -> Seq<u8>
    decreases entries.len(),
{
    if entries.len() == 0 {
        Seq::empty()
    } else {
        comma_terminated(entries.drop_last()) + entries.last().spec_bytes() + seq![44u8]
    }
}

pub open spec fn admission_cohort_split_rule(value: &str, result: Option<Vec<&str>>) -> bool {
    match result {
        None => comma_count(value.spec_bytes()) >= 16,
        Some(entries) => {
            &&& 1 <= entries@.len() <= 16
            &&& entries@.len() == comma_count(value.spec_bytes()) + 1
            &&& comma_terminated(entries@) == value.spec_bytes().push(44u8)
            &&& forall|i: int| 0 <= i < entries@.len() ==>
                !(#[trigger] entries@[i]).spec_bytes().contains(44u8)
        }
    }
}

pub open spec fn admission_agent_token(text: Seq<char>) -> bool {
    crate::process_config_decision::process_token_rule(
        TokenKind::AdmissionAgent,
        vstd::utf8::encode_utf8(text),
        true,
    )
}

pub open spec fn admission_cohort_entries_rule(entries: Seq<&str>, valid: bool) -> bool {
    valid == (entries.len() <= 16
        && (forall|i: int| 0 <= i < entries.len() ==> admission_agent_token((#[trigger] entries[i])@))
        && (forall|i: int, j: int| #![trigger entries[i], entries[j]]
            0 <= i < j < entries.len() ==> entries[i]@ != entries[j]@))
}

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
