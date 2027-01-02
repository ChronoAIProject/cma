use vstd::string::StringSliceAdditionalSpecFns;

pub use self::ledger_hex::{ledger_hex_rule, lower_hex as ledger_hex_for_verus};

verus! {

pub open spec fn ledger_hex_sha256_rule(bytes: Seq<u8>) -> bool {
    ledger_hex_rule(bytes, 64)
}

pub open spec fn ledger_receipt_digest_valid(value: Option<&str>) -> bool {
    match value {
        Some(text) => ledger_hex_sha256_rule(text.spec_bytes()),
        None => true,
    }
}

pub open spec fn ledger_receipt_digests_rule(values: Seq<Option<&str>>, accepted: bool) -> bool {
    accepted == (forall |i: int| 0 <= i < values.len()
        ==> ledger_receipt_digest_valid(#[trigger] values[i]))
}

}

verus! {
pub mod binding_rules {
    pub use super::conditions::{binding_artifact_size_valid, binding_validation_rule, check_field,
        check_revision, validate_binding, BindingFields, BindingTextField};
}
}
