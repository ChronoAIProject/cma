#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DOCUMENT_SCHEMA_VERSION: i64 = 1;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("legacy_write_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LegacyBudgetWrite<'a> {
    pub key: &'a str,
    pub schema_version: i64,
    pub guarded_field: &'static str,
    pub must_exist: bool,
    pub upsert: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    legacy_write_rule(key, certified, result),
))]
pub fn legacy_write(key: &str, certified: bool) -> Option<LegacyBudgetWrite<'_>> {
    if certified {
        return None;
    }
    Some(LegacyBudgetWrite {
        key,
        schema_version: DOCUMENT_SCHEMA_VERSION,
        guarded_field: "record.certification",
        must_exist: false,
        upsert: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_budget_write_preserves_the_certification_fence() {
        let key = "turn:fixture-agent:2";
        let plan = legacy_write(key, false).unwrap();
        assert_eq!(plan.key, key);
        assert_eq!(plan.schema_version, 1);
        assert_eq!(plan.guarded_field, "record.certification");
        assert!(!plan.must_exist);
        assert!(plan.upsert);
        assert!(legacy_write(key, true).is_none());
    }
}
