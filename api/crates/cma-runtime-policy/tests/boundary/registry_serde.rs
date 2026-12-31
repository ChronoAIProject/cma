use std::{fmt, marker::PhantomData};

use serde::{
    de::{self, DeserializeSeed, EnumAccess, VariantAccess, Visitor},
    ser::{self, Impossible},
    Deserialize, Deserializer, Serialize, Serializer,
};

type Variant = (&'static str, u32, &'static str);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Enum,
    Variant,
    Seed,
    Identifier,
    Unit,
}

const STEPS: [Step; 5] = [
    Step::Enum,
    Step::Variant,
    Step::Seed,
    Step::Identifier,
    Step::Unit,
];

#[derive(Debug, PartialEq, Eq)]
enum Error {
    Write(Variant),
    Read(Step),
    InvalidOrdinal(u64, String),
    InvalidType(String, String),
    UnknownVariant(String, &'static [&'static str]),
    Custom(String),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for Error {}

impl ser::Error for Error {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self::Custom(message.to_string())
    }
}

impl de::Error for Error {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Self::Custom(message.to_string())
    }

    fn invalid_value(unexpected: de::Unexpected<'_>, expected: &dyn de::Expected) -> Self {
        let de::Unexpected::Unsigned(ordinal) = unexpected else {
            panic!("expected an unsigned ordinal, got {unexpected}");
        };
        Self::InvalidOrdinal(ordinal, expected.to_string())
    }

    fn invalid_type(unexpected: de::Unexpected<'_>, expected: &dyn de::Expected) -> Self {
        Self::InvalidType(unexpected.to_string(), expected.to_string())
    }

    fn unknown_variant(tag: &str, variants: &'static [&'static str]) -> Self {
        Self::UnknownVariant(tag.into(), variants)
    }
}

struct Output {
    refuse: bool,
}

macro_rules! unexpected_serialization {
    ($(fn $method:ident $(<$value:ident>)? ($($argument:ty),*) -> $output:ident;)+) => {
        $(fn $method $(<$value: ?Sized + Serialize>)? (self, $(_: $argument),*)
            -> Result<Self::$output, Self::Error>
        {
            panic!("unexpected Serializer::{}", stringify!($method))
        })+
    };
}

impl Serializer for Output {
    type Ok = Variant;
    type Error = Error;
    type SerializeSeq = Impossible<Variant, Error>;
    type SerializeTuple = Self::SerializeSeq;
    type SerializeTupleStruct = Self::SerializeSeq;
    type SerializeTupleVariant = Self::SerializeSeq;
    type SerializeMap = Self::SerializeSeq;
    type SerializeStruct = Self::SerializeSeq;
    type SerializeStructVariant = Self::SerializeSeq;

    fn serialize_unit_variant(
        self,
        name: &'static str,
        ordinal: u32,
        tag: &'static str,
    ) -> Result<Variant, Error> {
        let observed = (name, ordinal, tag);
        if self.refuse {
            return Err(Error::Write(observed));
        }
        Ok(observed)
    }

    fn is_human_readable(&self) -> bool {
        panic!("unit variant serialization queried the format")
    }

    unexpected_serialization! {
        fn serialize_bool(bool) -> Ok;
        fn serialize_i8(i8) -> Ok;
        fn serialize_i16(i16) -> Ok;
        fn serialize_i32(i32) -> Ok;
        fn serialize_i64(i64) -> Ok;
        fn serialize_i128(i128) -> Ok;
        fn serialize_u8(u8) -> Ok;
        fn serialize_u16(u16) -> Ok;
        fn serialize_u32(u32) -> Ok;
        fn serialize_u64(u64) -> Ok;
        fn serialize_u128(u128) -> Ok;
        fn serialize_f32(f32) -> Ok;
        fn serialize_f64(f64) -> Ok;
        fn serialize_char(char) -> Ok;
        fn serialize_str(&str) -> Ok;
        fn serialize_bytes(&[u8]) -> Ok;
        fn serialize_none() -> Ok;
        fn serialize_some<T>(&T) -> Ok;
        fn serialize_unit() -> Ok;
        fn serialize_unit_struct(&'static str) -> Ok;
        fn serialize_newtype_struct<T>(&'static str, &T) -> Ok;
        fn serialize_newtype_variant<T>(&'static str, u32, &'static str, &T) -> Ok;
        fn serialize_seq(Option<usize>) -> SerializeSeq;
        fn serialize_tuple(usize) -> SerializeTuple;
        fn serialize_tuple_struct(&'static str, usize) -> SerializeTupleStruct;
        fn serialize_tuple_variant(&'static str, u32, &'static str, usize) -> SerializeTupleVariant;
        fn serialize_map(Option<usize>) -> SerializeMap;
        fn serialize_struct(&'static str, usize) -> SerializeStruct;
        fn serialize_struct_variant(&'static str, u32, &'static str, usize) -> SerializeStructVariant;
    }
}

#[derive(Clone, Copy)]
enum Identifier {
    Ordinal(u64),
    Text(&'static str),
    BorrowedText(&'static str),
    Bytes(&'static [u8]),
    BorrowedBytes(&'static [u8]),
    Bool,
}

struct Input<'a> {
    name: &'static str,
    expecting: &'static str,
    variants: &'a [&'static str],
    identifier: Identifier,
    refuse: Option<Step>,
    steps: Vec<Step>,
}

impl Input<'_> {
    fn record(&mut self, step: Step) -> Result<(), Error> {
        self.steps.push(step);
        if self.refuse == Some(step) {
            return Err(Error::Read(step));
        }
        Ok(())
    }

    fn assert_steps(&mut self, count: usize) {
        assert_eq!(self.steps.as_slice(), &STEPS[..count]);
        self.steps.clear();
    }
}

impl<'de> Deserializer<'de> for &mut Input<'_> {
    type Error = Error;

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        assert_eq!(name, self.name);
        assert_eq!(variants, self.variants);
        assert_eq!((&visitor as &dyn de::Expected).to_string(), self.expecting);
        self.record(Step::Enum)?;
        visitor.visit_enum(self)
    }

    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        assert_eq!(
            (&visitor as &dyn de::Expected).to_string(),
            "variant identifier"
        );
        self.record(Step::Identifier)?;
        match self.identifier {
            Identifier::Ordinal(ordinal) => visitor.visit_u64(ordinal),
            Identifier::Text(tag) => visitor.visit_str(tag),
            Identifier::BorrowedText(tag) => visitor.visit_borrowed_str(tag),
            Identifier::Bytes(tag) => visitor.visit_bytes(tag),
            Identifier::BorrowedBytes(tag) => visitor.visit_borrowed_bytes(tag),
            Identifier::Bool => visitor.visit_bool(true),
        }
    }

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Error> {
        panic!("expected enum or identifier dispatch")
    }

    fn is_human_readable(&self) -> bool {
        panic!("unit variant deserialization queried the format")
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes
        byte_buf option unit unit_struct newtype_struct seq tuple tuple_struct map
        struct ignored_any
    }
}

impl<'de> EnumAccess<'de> for &mut Input<'_> {
    type Error = Error;
    type Variant = Self;

    fn variant<T: Deserialize<'de>>(self) -> Result<(T, Self::Variant), Error> {
        self.record(Step::Variant)?;
        self.variant_seed(PhantomData::<T>)
    }

    fn variant_seed<S: DeserializeSeed<'de>>(
        self,
        seed: S,
    ) -> Result<(S::Value, Self::Variant), Error> {
        self.record(Step::Seed)?;
        let value = seed.deserialize(&mut *self)?;
        Ok((value, self))
    }
}

impl<'de> VariantAccess<'de> for &mut Input<'_> {
    type Error = Error;

    fn unit_variant(self) -> Result<(), Error> {
        self.record(Step::Unit)
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, _: T) -> Result<T::Value, Error> {
        panic!("expected a unit variant")
    }

    fn tuple_variant<V: Visitor<'de>>(self, _: usize, _: V) -> Result<V::Value, Error> {
        panic!("expected a unit variant")
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, Error> {
        panic!("expected a unit variant")
    }
}

pub(super) fn assert_enum_contract<T>(
    name: &'static str,
    expecting: &'static str,
    table: &[(T, &'static str)],
    first_invalid: u64,
    ordinal_expectation: &str,
    padded_tag: &'static str,
) where
    T: Copy + fmt::Debug + PartialEq + Serialize + for<'de> Deserialize<'de>,
{
    let variants: Vec<_> = table.iter().map(|&(_, tag)| tag).collect();
    let mut input = Input {
        name,
        expecting,
        variants: &variants,
        identifier: Identifier::Ordinal(0),
        refuse: None,
        steps: Vec::new(),
    };

    for (ordinal, &(value, tag)) in (0u32..).zip(table) {
        let expected = (name, ordinal, tag);
        assert_eq!(value.serialize(Output { refuse: false }), Ok(expected));
        assert_eq!(
            value.serialize(Output { refuse: true }),
            Err(Error::Write(expected))
        );
        for identifier in [
            Identifier::Ordinal(ordinal.into()),
            Identifier::Text(tag),
            Identifier::BorrowedText(tag),
            Identifier::Bytes(tag.as_bytes()),
            Identifier::BorrowedBytes(tag.as_bytes()),
        ] {
            input.identifier = identifier;
            assert_eq!(T::deserialize(&mut input), Ok(value));
            input.assert_steps(5);

            for (index, &step) in STEPS.iter().enumerate() {
                input.refuse = Some(step);
                assert_eq!(T::deserialize(&mut input), Err(Error::Read(step)));
                input.assert_steps(index + 1);
            }
            input.refuse = None;
        }
    }

    for ordinal in [first_invalid, (1u64 << 32) + 1, u64::MAX] {
        input.identifier = Identifier::Ordinal(ordinal);
        assert_eq!(
            T::deserialize(&mut input),
            Err(Error::InvalidOrdinal(ordinal, ordinal_expectation.into()))
        );
        input.assert_steps(4);
    }
    for (identifier, unknown) in [
        (Identifier::Text("unknown_tag"), "unknown_tag"),
        (Identifier::BorrowedText("unknown_tag"), "unknown_tag"),
        (Identifier::Bytes(b"unknown_tag"), "unknown_tag"),
        (Identifier::BorrowedBytes(b"unknown_tag"), "unknown_tag"),
        (Identifier::Bytes(b"\xff"), "\u{fffd}"),
        (Identifier::BorrowedBytes(b"\xff"), "\u{fffd}"),
        (Identifier::Text(padded_tag), padded_tag),
        (Identifier::BorrowedText(padded_tag), padded_tag),
        (Identifier::Bytes(padded_tag.as_bytes()), padded_tag),
        (Identifier::BorrowedBytes(padded_tag.as_bytes()), padded_tag),
    ] {
        input.identifier = identifier;
        match T::deserialize(&mut input) {
            Err(Error::UnknownVariant(tag, alternatives)) => {
                assert_eq!(tag, unknown);
                assert_eq!(alternatives, input.variants);
            }
            other => panic!("expected an unknown variant, got {other:?}"),
        }
        input.assert_steps(4);
    }

    input.identifier = Identifier::Bool;
    assert_eq!(
        T::deserialize(&mut input),
        Err(Error::InvalidType(
            "boolean `true`".into(),
            "variant identifier".into(),
        ))
    );
    input.assert_steps(4);
}
