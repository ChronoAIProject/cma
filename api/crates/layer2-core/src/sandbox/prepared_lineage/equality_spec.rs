verus! {

pub enum FieldValue {
    Text(Seq<char>),
    OptionalText(Option<Seq<char>>),
    Number(u64),
    OptionalNumber(Option<u64>),
    Flag(bool),
    OptionalFlag(Option<bool>),
    Length(usize),
    Tag(u8),
}

pub open spec fn prepared_field_value(field: &Field<'_>) -> FieldValue {
    match field {
        Field::Text(value) => FieldValue::Text(value@),
        Field::OptionalText(value) => FieldValue::OptionalText(match value { Some(text) => Some(text@), None => None }),
        Field::Number(value) => FieldValue::Number(*value),
        Field::OptionalNumber(value) => FieldValue::OptionalNumber(*value),
        Field::Flag(value) => FieldValue::Flag(*value),
        Field::OptionalFlag(value) => FieldValue::OptionalFlag(*value),
        Field::Length(value) => FieldValue::Length(*value),
        Field::Tag(value) => FieldValue::Tag(*value),
    }
}

pub open spec fn prepared_field_matches(left: &Field<'_>, right: &Field<'_>) -> bool {
    prepared_field_value(left) == prepared_field_value(right)
}

pub open spec fn prepared_field_equality_rule(left: &Field<'_>, right: &Field<'_>, equal: bool) -> bool {
    equal == prepared_field_matches(left, right)
}

pub open spec fn prepared_fields_equality_rule(left: &[Field<'_>], right: &[Field<'_>], equal: bool) -> bool {
    equal == (field_values(left@) == field_values(right@))
}

pub open spec fn field_values(fields: Seq<Field<'_>>) -> Seq<FieldValue> {
    fields.map_values(|field: Field<'_>| prepared_field_value(&field))
}

} // verus!
