#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_decode_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeRoute {
    Bounded,
    Legacy,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures runtime_decode_route_rule(bounded, route)))]
pub fn runtime_decode_route(bounded: bool) -> DecodeRoute {
    if bounded {
        DecodeRoute::Bounded
    } else {
        DecodeRoute::Legacy
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberVisit {
    Unsigned(u64),
    Signed(i64),
    Float,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures runtime_number_visit_rule(unsigned, signed, route)))]
pub fn runtime_number_visit(unsigned: Option<u64>, signed: Option<i64>) -> NumberVisit {
    match (unsigned, signed) {
        (Some(value), _) => NumberVisit::Unsigned(value),
        (None, Some(value)) => NumberVisit::Signed(value),
        (None, None) => NumberVisit::Float,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EnumInput<'a, Object> {
    Name(&'a str),
    Object(&'a Object, usize),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum EnumVisit<'a, Object> {
    Name(&'a str),
    Object(&'a Object),
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures runtime_enum_visit_rule(input, route)))]
pub fn runtime_enum_visit<Object>(input: EnumInput<'_, Object>) -> EnumVisit<'_, Object> {
    match input {
        EnumInput::Name(name) => EnumVisit::Name(name),
        EnumInput::Object(object, 1) => EnumVisit::Object(object),
        _ => EnumVisit::Invalid,
    }
}
