use serde::ser::Impossible;
use serde::{Serialize, Serializer};
use std::fmt;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Primitive {
    Text(String),
    Unsigned(u64),
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
enum ProbeError {
    #[error("serializer refused with code {0}")]
    Refused(u8),
    #[error("unexpected serializer method")]
    Unexpected,
    #[error("{0}")]
    Custom(String),
}

impl serde::ser::Error for ProbeError {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self::Custom(message.to_string())
    }
}

struct Probe<'a> {
    calls: &'a mut Vec<Primitive>,
    outcome: Result<u16, ProbeError>,
}

macro_rules! reject_other_primitives {
    ($(fn $method:ident $(<$value:ident>)? ($($arg:ident: $arg_type:ty),*) -> $ok:ty;)*) => {
        $(
            fn $method $(<$value: ?Sized + Serialize>)? (self, $($arg: $arg_type),*)
                -> Result<$ok, Self::Error>
            {
                Err(ProbeError::Unexpected)
            }
        )*
    };
}

impl Serializer for Probe<'_> {
    type Ok = u16;
    type Error = ProbeError;
    type SerializeSeq = Impossible<Self::Ok, Self::Error>;
    type SerializeTuple = Impossible<Self::Ok, Self::Error>;
    type SerializeTupleStruct = Impossible<Self::Ok, Self::Error>;
    type SerializeTupleVariant = Impossible<Self::Ok, Self::Error>;
    type SerializeMap = Impossible<Self::Ok, Self::Error>;
    type SerializeStruct = Impossible<Self::Ok, Self::Error>;
    type SerializeStructVariant = Impossible<Self::Ok, Self::Error>;

    fn serialize_str(self, value: &str) -> Result<Self::Ok, Self::Error> {
        self.calls.push(Primitive::Text(value.to_owned()));
        self.outcome
    }

    fn serialize_u64(self, value: u64) -> Result<Self::Ok, Self::Error> {
        self.calls.push(Primitive::Unsigned(value));
        self.outcome
    }

    fn collect_str<T: ?Sized + fmt::Display>(self, _: &T) -> Result<Self::Ok, Self::Error> {
        Err(ProbeError::Unexpected)
    }

    reject_other_primitives! {
        fn serialize_bool(_value: bool) -> Self::Ok;
        fn serialize_i8(_value: i8) -> Self::Ok;
        fn serialize_i16(_value: i16) -> Self::Ok;
        fn serialize_i32(_value: i32) -> Self::Ok;
        fn serialize_i64(_value: i64) -> Self::Ok;
        fn serialize_i128(_value: i128) -> Self::Ok;
        fn serialize_u8(_value: u8) -> Self::Ok;
        fn serialize_u16(_value: u16) -> Self::Ok;
        fn serialize_u32(_value: u32) -> Self::Ok;
        fn serialize_u128(_value: u128) -> Self::Ok;
        fn serialize_f32(_value: f32) -> Self::Ok;
        fn serialize_f64(_value: f64) -> Self::Ok;
        fn serialize_char(_value: char) -> Self::Ok;
        fn serialize_bytes(_value: &[u8]) -> Self::Ok;
        fn serialize_none() -> Self::Ok;
        fn serialize_some<T>(_value: &T) -> Self::Ok;
        fn serialize_unit() -> Self::Ok;
        fn serialize_unit_struct(_name: &'static str) -> Self::Ok;
        fn serialize_unit_variant(_name: &'static str, _index: u32, _variant: &'static str) -> Self::Ok;
        fn serialize_newtype_struct<T>(_name: &'static str, _value: &T) -> Self::Ok;
        fn serialize_newtype_variant<T>(_name: &'static str, _index: u32, _variant: &'static str, _value: &T) -> Self::Ok;
        fn serialize_seq(_len: Option<usize>) -> Self::SerializeSeq;
        fn serialize_tuple(_len: usize) -> Self::SerializeTuple;
        fn serialize_tuple_struct(_name: &'static str, _len: usize) -> Self::SerializeTupleStruct;
        fn serialize_tuple_variant(_name: &'static str, _index: u32, _variant: &'static str, _len: usize) -> Self::SerializeTupleVariant;
        fn serialize_map(_len: Option<usize>) -> Self::SerializeMap;
        fn serialize_struct(_name: &'static str, _len: usize) -> Self::SerializeStruct;
        fn serialize_struct_variant(_name: &'static str, _index: u32, _variant: &'static str, _len: usize) -> Self::SerializeStructVariant;
    }
}

pub(super) fn check(value: &impl Serialize, expected: Primitive) {
    for outcome in [Ok(419), Err(ProbeError::Refused(73))] {
        let mut calls = Vec::new();
        let actual = value.serialize(Probe {
            calls: &mut calls,
            outcome: outcome.clone(),
        });
        assert_eq!(calls.as_slice(), std::slice::from_ref(&expected));
        assert_eq!(actual, outcome);
    }
}
