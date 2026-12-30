use serde::ser::{Error, Impossible};
use serde::{Serialize, Serializer};

/// Observe all of Serde's unit-variant arguments, including the index JSON omits.
pub(crate) enum UnitVariant {
    Capture,
    Refuse,
}

macro_rules! reject_other_methods {
    ($(fn $method:ident $(<$value:ident>)? ($($arg:ident: $arg_type:ty),*) -> $output:ty;)+) => {
        $(
            fn $method$(<$value: ?Sized + Serialize>)?(self, $($arg: $arg_type),*)
                -> Result<$output, Self::Error>
            {
                Err(Self::Error::custom("expected serialize_unit_variant"))
            }
        )+
    };
}

impl Serializer for UnitVariant {
    type Ok = (&'static str, u32, &'static str);
    type Error = serde_json::Error;
    type SerializeSeq = Impossible<Self::Ok, Self::Error>;
    type SerializeTuple = Impossible<Self::Ok, Self::Error>;
    type SerializeTupleStruct = Impossible<Self::Ok, Self::Error>;
    type SerializeTupleVariant = Impossible<Self::Ok, Self::Error>;
    type SerializeMap = Impossible<Self::Ok, Self::Error>;
    type SerializeStruct = Impossible<Self::Ok, Self::Error>;
    type SerializeStructVariant = Impossible<Self::Ok, Self::Error>;

    fn serialize_unit_variant(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
    ) -> Result<Self::Ok, Self::Error> {
        match self {
            Self::Capture => Ok((name, index, variant)),
            Self::Refuse => Err(Self::Error::custom("synthetic variant refusal")),
        }
    }

    reject_other_methods! {
        fn serialize_bool(_value: bool) -> Self::Ok;
        fn serialize_i8(_value: i8) -> Self::Ok;
        fn serialize_i16(_value: i16) -> Self::Ok;
        fn serialize_i32(_value: i32) -> Self::Ok;
        fn serialize_i64(_value: i64) -> Self::Ok;
        fn serialize_i128(_value: i128) -> Self::Ok;
        fn serialize_u8(_value: u8) -> Self::Ok;
        fn serialize_u16(_value: u16) -> Self::Ok;
        fn serialize_u32(_value: u32) -> Self::Ok;
        fn serialize_u64(_value: u64) -> Self::Ok;
        fn serialize_u128(_value: u128) -> Self::Ok;
        fn serialize_f32(_value: f32) -> Self::Ok;
        fn serialize_f64(_value: f64) -> Self::Ok;
        fn serialize_char(_value: char) -> Self::Ok;
        fn serialize_str(_value: &str) -> Self::Ok;
        fn serialize_bytes(_value: &[u8]) -> Self::Ok;
        fn serialize_none() -> Self::Ok;
        fn serialize_some<T>(_value: &T) -> Self::Ok;
        fn serialize_unit() -> Self::Ok;
        fn serialize_unit_struct(_name: &'static str) -> Self::Ok;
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
