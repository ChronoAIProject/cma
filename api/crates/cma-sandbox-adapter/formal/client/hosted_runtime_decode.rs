use cma_sandbox_adapter::runtime_decode_policy::{
    runtime_decode_route, runtime_enum_visit, runtime_number_visit, DecodeRoute, EnumInput,
    EnumVisit, NumberVisit,
};
use vstd::prelude::*;

verus! {

fn check_runtime_decode_route(bounded: bool) {
    let route = runtime_decode_route(bounded);
    assert(!bounded ==> route is Legacy);
    let bounded = runtime_decode_route(true);
    assert(bounded is Bounded); // checks runtime_decode_route_rule with check_runtime_decode_route in hosted_runtime_decode::runtime_decoder_keeps_the_exact_error_mode
    let legacy = runtime_decode_route(false);
    assert(legacy is Legacy);
}

fn check_runtime_number_visit(unsigned: Option<u64>, signed: Option<i64>) {
    let route = runtime_number_visit(unsigned, signed);
    assert(match route {
        NumberVisit::Signed(selected) => unsigned is None && signed == Some(selected),
        _ => true,
    });
    assert(route is Float ==> unsigned is None && signed is None);
    let priority = runtime_number_visit(Some(42), Some(-3));
    assert(matches!(priority, NumberVisit::Unsigned(42))); // checks runtime_number_visit_rule with check_runtime_number_visit in hosted_runtime_decode::runtime_decoder_preserves_visits_and_payloads
    let signed = runtime_number_visit(None, Some(-3));
    assert(matches!(signed, NumberVisit::Signed(-3)));
    let floating = runtime_number_visit(None, None);
    assert(floating is Float);
}

fn check_runtime_enum_visit<'a>(object: &'a u8, count: usize) {
    let route = runtime_enum_visit(EnumInput::Object(object, count));
    assert(match route {
        EnumVisit::Object(selected) => count == 1 && selected == object,
        _ => true,
    });
    let one = runtime_enum_visit(EnumInput::Object(object, 1));
    assert(matches!(one, EnumVisit::Object(selected) if selected == object)); // checks runtime_enum_visit_rule with check_runtime_enum_visit in hosted_runtime_decode::runtime_decoder_requires_one_external_tag
    let zero = runtime_enum_visit(EnumInput::Object(object, 0));
    let two = runtime_enum_visit(EnumInput::Object(object, 2));
    assert(matches!(zero, EnumVisit::Invalid) && matches!(two, EnumVisit::Invalid));
    let literal = runtime_enum_visit::<u8>(EnumInput::Name("literal"));
    assert(match literal {
        EnumVisit::Name(name) => name@ == "literal"@,
        _ => false,
    });
}

}
