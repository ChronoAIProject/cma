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

pub proof fn lemma_comma_count_matches_multiset(bytes: Seq<u8>)
    ensures comma_count(bytes) == bytes.to_multiset().count(44u8),
    decreases bytes.len(),
{
    broadcast use vstd::multiset::group_multiset_axioms;
    reveal_with_fuel(comma_count, 2);
    if bytes.len() == 0 {
        assert(bytes =~= Seq::<u8>::empty());
        bytes.to_multiset_ensures();
    } else {
        let rest = bytes.drop_first();
        lemma_comma_count_matches_multiset(rest);
        assert(bytes =~= rest.insert(0, bytes[0]));
        vstd::seq_lib::to_multiset_insert(rest, 0, bytes[0]);
    }
}

proof fn lemma_no_comma_count(bytes: Seq<u8>)
    requires !bytes.contains(44),
    ensures comma_count(bytes) == 0,
    decreases bytes.len(),
{
    if bytes.len() > 0 {
        assert(bytes[0] != 44);
        assert(!bytes.drop_first().contains(44)) by {
            if bytes.drop_first().contains(44) {
                let i = choose|i: int| 0 <= i < bytes.drop_first().len()
                    && #[trigger] bytes.drop_first()[i] == 44;
                assert(bytes[i + 1] == 44);
            }
        };
        lemma_no_comma_count(bytes.drop_first());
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

proof fn lemma_comma_count_concat(left: Seq<u8>, right: Seq<u8>)
    ensures comma_count(left + right) == comma_count(left) + comma_count(right),
    decreases left.len(),
{
    reveal_with_fuel(comma_count, 2);
    if left.len() != 0 {
        lemma_comma_count_concat(left.drop_first(), right);
        assert((left + right).drop_first() =~= left.drop_first() + right);
        assert((left + right)[0] == left[0]);
    } else {
        assert(left + right =~= right);
    }
}

proof fn lemma_admission_comma_boundary(value: &str, cut: int)
    requires 0 <= cut < value.spec_bytes().len(), value.spec_bytes()[cut] == 44,
    ensures utf8::is_char_boundary(value.spec_bytes(), cut),
{
    utf8::encode_utf8_valid_utf8(value@);
    utf8::is_char_boundary_iff_not_is_continuation_byte(value.spec_bytes(), cut);
}

proof fn lemma_comma_followed_by_boundary(value: &str)
    requires 0 < value.spec_bytes().len(), value.spec_bytes()[0] == 44,
    ensures utf8::is_char_boundary(value.spec_bytes(), 1),
{
    let bytes = value.spec_bytes();
    utf8::encode_utf8_valid_utf8(value@);
    assert(utf8::length_of_first_scalar(bytes) == 1);
    reveal_with_fuel(utf8::is_char_boundary, 2);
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
