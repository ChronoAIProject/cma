use vstd::string::StringSliceAdditionalSpecFns;

pub use self::ledger_hex::{ledger_hex_rule, lower_hex as ledger_hex_for_verus};

verus! {

pub open spec fn ledger_hex_sha256_rule(bytes: Seq<u8>) -> bool {
    ledger_hex_rule(bytes, 64)
}

}

verus! {
pub mod binding_rules {
    pub use super::conditions::{binding_artifact_size_valid, binding_validation_rule, check_field,
        check_revision, validate_binding, validate_binding_for, BindingFields, BindingTextField};
}
}
