// Give verifier clients access to the same functions called by the crate.
pub mod checked_descriptor_validity {
    pub use crate::descriptor::{descriptor_fields, descriptor_fields_rule, descriptor_input, descriptor_protection, is_protected, kind_name, protection_input, validate_descriptor, Kind};
    pub use crate::descriptor_validity::{checked_label, valid_descriptor, valid_identifier};
    use vstd::prelude::*;
    use vstd::string::StringSliceAdditionalSpecFns;

    verus! {

    pub open spec fn kind_name_rule(kind: Kind, name: &str) -> bool {
        ||| (name@ == "bool"@ && kind == Kind::Bool)
        ||| (name@ == "integer"@ && kind == Kind::Integer)
        ||| (name@ == "duration_ns"@ && kind == Kind::Duration)
        ||| (name@ == "f32"@ && kind == Kind::Float32)
        ||| (name@ == "f64"@ && kind == Kind::Float64)
        ||| (name@ == "enum"@ && kind == Kind::Enum)
        ||| (name@ == "http_origin"@ && kind == Kind::HttpOrigin)
        ||| (name@ == "http_origin_list"@ && kind == Kind::HttpOriginList)
        ||| (name@ == "secret"@ && kind == Kind::Protected)
        ||| (name@ == "bundle"@ && kind == Kind::Bundle)
        ||| (name@ == "optional_bool"@ && kind == Kind::OptionalBool)
        ||| (name@ == "optional_integer"@ && kind == Kind::OptionalInteger)
        ||| (name@ == "optional_duration_ns"@ && kind == Kind::OptionalDuration)
    }

    pub open spec fn identifier_byte(byte: u8) -> bool {
        (65 <= byte <= 90) || (97 <= byte <= 122) || (48 <= byte <= 57)
            || byte == 95 || byte == 46 || byte == 45
    }

    pub open spec fn identifier_bytes(bytes: Seq<u8>, max_bytes: int) -> bool {
        &&& 1 <= bytes.len() <= max_bytes
        &&& forall|index: int| 0 <= index < bytes.len() ==> identifier_byte(#[trigger] bytes[index])
    }

    pub open spec fn identifier_rule(bytes: Seq<u8>, max_bytes: int, accepted: bool) -> bool {
        accepted == identifier_bytes(bytes, max_bytes)
    }

    pub open spec fn name_rule(name: &str) -> bool {
        identifier_bytes(name.spec_bytes(), 100)
    }

    pub open spec fn label_rule(label: &str) -> bool {
        identifier_bytes(label.spec_bytes(), 32)
    }

    pub open spec fn descriptor_rule(
        name: &str,
        dependencies: Seq<&str>,
        labels: Seq<&str>,
        deferred: bool,
        has_reason: bool,
        accepted: bool,
    ) -> bool {
        let valid_fields = name_rule(name)
            && (forall |index: int| 0 <= index < dependencies.len()
                ==> name_rule(#[trigger] dependencies[index]))
            && (forall |index: int| 0 <= index < labels.len()
                ==> label_rule(#[trigger] labels[index]));
        accepted == (valid_fields && deferred == has_reason)
    }

    pub open spec fn label_at(labels: Seq<&'static str>, index: int, result: Option<&'static str>) -> bool {
        if 0 <= index < labels.len() && label_rule(labels[index]) {
            result == Some(labels[index])
        } else {
            result is None
        }
    }

    }
}
