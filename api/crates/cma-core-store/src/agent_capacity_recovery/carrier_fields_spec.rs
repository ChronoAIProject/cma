verus! {

pub open spec fn field_present(keys: Seq<&str>, key: &str) -> bool {
    exists |i: int| 0 <= i < keys.len() && (#[trigger] keys[i])@ == key@
}

pub open spec fn field_allowed(required: Seq<&str>, optional: Seq<&str>, key: &str) -> bool {
    field_present(required, key) || field_present(optional, key)
}

pub open spec fn recovery_carrier_field_member(key: &str, keys: Seq<&str>, found: bool) -> bool {
    found == field_present(keys, key)
}

pub open spec fn recovery_carrier_fields_rule(
    observed: Seq<&str>, required: Seq<&str>, optional: Seq<&str>, allowed: bool,
) -> bool {
    let required_present = forall |i: int| 0 <= i < required.len() ==> field_present(observed, #[trigger] required[i]);
    let observed_allowed = forall |i: int| 0 <= i < observed.len() ==> field_allowed(required, optional, #[trigger] observed[i]);
    allowed == (required_present && observed_allowed)
}

}
