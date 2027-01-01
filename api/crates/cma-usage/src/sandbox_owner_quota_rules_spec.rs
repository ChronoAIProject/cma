verus! {

pub open spec fn sandbox_owner_quota_decode_rule(
    field: OwnerQuotaField,
    quota: Option<SandboxQuotaOverride>,
) -> bool {
    match field {
        OwnerQuotaField::Missing => quota == Some(SandboxQuotaOverride { revision: 0, limit: None }),
        OwnerQuotaField::Invalid => quota is None,
        OwnerQuotaField::Present { fields, revision: Some(revision), limit } => {
            let valid_revision = 1 <= revision && revision as int <= MAX_OWNER_QUOTA_REVISION as int;
            let valid_limit = match limit {
                OwnerQuotaLimitField::Cleared => true,
                OwnerQuotaLimitField::Integer(value) => 0 <= value && value as int <= u16::MAX as int,
                OwnerQuotaLimitField::Invalid => false,
            };
            &&& (quota is Some) == (fields == 2 && valid_revision && valid_limit)
            &&& match quota {
                Some(decoded) => {
                    &&& decoded.revision as int == revision as int
                    &&& match limit {
                        OwnerQuotaLimitField::Cleared => decoded.limit is None,
                        OwnerQuotaLimitField::Integer(value) => decoded.limit is Some
                            && decoded.limit->0 as int == value as int,
                        OwnerQuotaLimitField::Invalid => false,
                    }
                },
                None => true,
            }
        },
        OwnerQuotaField::Present { revision: None, .. } => quota is None,
    }
}

pub open spec fn sandbox_owner_quota_write_rule(actual: u64, expected: u64, write: OwnerQuotaWrite) -> bool {
    match write {
        OwnerQuotaWrite::Conflict { actual: observed } => actual != expected && observed == actual,
        OwnerQuotaWrite::Exhausted => actual == expected && expected >= MAX_OWNER_QUOTA_REVISION,
        OwnerQuotaWrite::First { revision } => actual == 0 && expected == 0 && revision == 1,
        OwnerQuotaWrite::Existing { old_revision, revision } => {
            &&& actual == expected
            &&& 0 < expected < MAX_OWNER_QUOTA_REVISION
            &&& old_revision as int == expected as int
            &&& revision as int == expected as int + 1
        },
    }
}

pub open spec fn sandbox_owner_quota_read_cohort_rule(limit: Option<u16>, read: bool) -> bool {
    read == (limit is Some)
}

pub open spec fn sandbox_owner_quota_public_limit_rule(
    limit: Option<u16>, public: bool, result: Option<u16>,
) -> bool {
    result == if public { limit } else { None }
}

}
