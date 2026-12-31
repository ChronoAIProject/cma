verus! {

pub open spec fn runtime_decode_route_rule(bounded: bool, route: DecodeRoute) -> bool {
    (route is Bounded) == bounded
}

pub open spec fn runtime_number_visit_rule(
    unsigned: Option<u64>, signed: Option<i64>, route: NumberVisit,
) -> bool {
    match route {
        NumberVisit::Unsigned(value) => unsigned == Some(value),
        NumberVisit::Signed(value) => unsigned is None && signed == Some(value),
        NumberVisit::Float => unsigned is None && signed is None,
    }
}

pub open spec fn runtime_enum_visit_rule<Object>(
    input: EnumInput<'_, Object>, route: EnumVisit<'_, Object>,
) -> bool {
    match (input, route) {
        (EnumInput::Name(name), EnumVisit::Name(selected)) => selected == name,
        (EnumInput::Object(object, count), EnumVisit::Object(selected)) =>
            count == 1 && selected == object,
        (EnumInput::Object(_, count), EnumVisit::Invalid) => count != 1,
        (EnumInput::Other, EnumVisit::Invalid) => true,
        _ => false,
    }
}

}
