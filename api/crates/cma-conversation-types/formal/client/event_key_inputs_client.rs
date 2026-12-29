use cma_conversation_types::sandbox::agent_io::checked::{
    external_event_key_fields, external_event_key_inputs,
};

verus! {

pub fn check_external_event_key_inputs(authority: &str, conversation: &str, event: &str) {
    let (first, second, third) = external_event_key_inputs(authority, conversation, event);
    assert(first@ == authority@ && second@ == conversation@ && third@ == event@); // checks external_event_key_fields with check_external_event_key_inputs in boundary::events::event_key_pins_tuple_order_framing_and_utf8_bytes
}

proof fn external_event_key_field_literals() {
    reveal_strlit("A:B");
    reveal_strlit("C");
    reveal_strlit("E");
    reveal_strlit("");
    assert(external_event_key_fields("A:B", "C", "E", ("A:B", "C", "E")));
    assert(!external_event_key_fields("A:B", "C", "E", ("C", "A:B", "E")));
    assert(!external_event_key_fields("A:B", "C", "E", ("C", "C", "E")));
    assert(!external_event_key_fields("A:B", "C", "E", ("A:B", "C", "")));
}

}
