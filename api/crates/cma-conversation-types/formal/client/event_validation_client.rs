use cma_conversation_types::sandbox::agent_io::checked::{
    event_fields_valid, event_result, event_text, external_event_text_allowed,
    render_runtime_reference, runtime_reference_text, validate_event_fields, EventText,
};

verus! {

pub fn check_event_text(field: ExternalEventField, text: &str) {
    let ghost too_long = match field {
        ExternalEventField::Identifier => text.spec_bytes().len() >= 513,
        ExternalEventField::Reference => text.spec_bytes().len() >= 4097,
        ExternalEventField::Payload => text.spec_bytes().len() >= 1_048_577,
    };
    let ghost all_white = forall|i: int| 0 <= i < text@.len() ==> text@[i].is_whitespace();
    let ghost has_control = exists|i: int| 0 <= i < text@.len() && {
        let n = (#[trigger] text@[i]) as u32;
        !(n >= 0x20 && (n <= 0x7e || n >= 0xa0))
    };
    let accepted = external_event_text_allowed(field, text);
    assert(accepted == !(too_long || all_white || has_control)); // checks event_text with check_event_text in boundary::events::each_identifier_and_reference_has_its_own_byte_limit
}

proof fn event_text_literal_cases() {
    reveal_strlit("");
    reveal_strlit(" A ");
    reveal_strlit("\u{3000}");
    reveal_strlit("X\u{009f}");
    assert(event_text(ExternalEventField::Identifier, "", false));
    assert(" A "@ =~= seq![' ', 'A', ' ']);
    assert(encode_utf8(seq![' ', 'A', ' ']).len() == 3) by (compute);
    assert(exists|i: int| 0 <= i < " A "@.len() && !(#[trigger] " A "@[i]).is_whitespace()) by {
        assert(!" A "@[1].is_whitespace());
    }
    assert(event_text(ExternalEventField::Identifier, " A ", true));
    assert(event_text(ExternalEventField::Identifier, "\u{3000}", false));
    assert(!forall|i: int| 0 <= i < "X\u{009f}"@.len() ==> {
        let scalar = #[trigger] "X\u{009f}"@[i];
        let code = scalar as u32;
        code >= 0x20 && (code <= 0x7e || code >= 0xa0)
    }) by {
        assert("X\u{009f}"@[1] == '\u{009f}');
    }
    assert(event_text(ExternalEventField::Reference, "X\u{009f}", false));
}

proof fn event_text_byte_edges(text: &str)
    requires
        text@.len() > 0,
        forall|i: int| 0 <= i < text@.len() ==> (#[trigger] text@[i]) == 'A',
{
    assert(text.spec_bytes().len() == 512 ==> event_text(ExternalEventField::Identifier, text, true));
    assert(text.spec_bytes().len() == 513 ==> event_text(ExternalEventField::Identifier, text, false));
    assert(text.spec_bytes().len() == 4096 ==> event_text(ExternalEventField::Reference, text, true));
    assert(text.spec_bytes().len() == 4097 ==> event_text(ExternalEventField::Reference, text, false));
}

pub fn check_event_validation(
    source: &str,
    provider: Option<&str>,
    conversation: &str,
    event: &str,
    reference: &str,
    object: bool,
    encoded: Option<usize>,
) {
    let ghost expected_text = event_text(ExternalEventField::Identifier, source, true)
        && match provider {
            Some(value) => event_text(ExternalEventField::Identifier, value, true),
            None => true,
        }
        && event_text(ExternalEventField::Identifier, conversation, true)
        && event_text(ExternalEventField::Identifier, event, true)
        && event_text(ExternalEventField::Reference, reference, true);
    let fields = EventText { source, provider, conversation, event, reference };
    let ghost initial = fields;
    let object_check = || -> (r: bool) ensures r == object { object };
    let encode = || -> (r: Option<usize>) ensures r == encoded { encoded };
    let result = validate_event_fields(fields, object_check, encode);
    let ghost expected = expected_text
        && object
        && match encoded {
            Some(bytes) => bytes < 1_048_577,
            None => false,
        };
    assert(event_result(&initial, object_check, encode, result));
    assert(event_fields_valid(&initial) == expected_text);
    assert(object_check.ensures((), true) == object);
    assert(encode.ensures((), encoded));
    assert((result is Ok) == expected) by { // checks event_result as event_validation with check_event_validation in boundary::events::payload_limit_counts_compact_json_bytes_including_escapes
        assert forall|n: usize| #[trigger] encode.ensures((), Some(n))
            implies encoded == Some(n) by {};
        if result is Ok {
            let bytes = choose|n: usize| #[trigger] encode.ensures((), Some(n)) && n <= 1_048_576;
            assert(encoded == Some(bytes));
        } else if expected {
            assert(encoded is Some);
            assert(encode.ensures((), Some(encoded->0)));
        }
    }
}

pub fn check_runtime_reference(reference: &str) {
    let rendered = render_runtime_reference(reference);
    let ghost prefix = seq!['\n', '\n', 'e', 'v', 'e', 'n', 't', '_', 'r', 'e', 'f', ':', ' '];
    proof {
        reveal_strlit("\n\nevent_ref: ");
        assert("\n\nevent_ref: "@ =~= prefix) by (compute);
    }
    assert(rendered@ =~= prefix + reference@); // checks runtime_reference_text with check_runtime_reference in boundary::events::runtime_reference_renders_the_verbatim_suffix
}

proof fn runtime_reference_literal_cases() {
    reveal_strlit("");
    reveal_strlit(" Ref/雪 ");
    reveal_strlit("\n\nevent_ref: ");
    reveal_strlit("\n\nevent_ref:  Ref/雪 ");
    reveal_strlit("\n\nevent_ref: Ref/雪");
    assert(runtime_reference_text("", "\n\nevent_ref: "@)) by (compute);
    assert(runtime_reference_text(" Ref/雪 ", "\n\nevent_ref:  Ref/雪 "@)) by (compute);
    assert(!runtime_reference_text(" Ref/雪 ", "\n\nevent_ref: Ref/雪"@)) by (compute);
}

}
