use cma_usage::sandbox_owner_quota_rules::*;
use vstd::prelude::*;

verus! {

fn check_sandbox_owner_quota_decode() {
    let absent = sandbox_owner_quota_decode(OwnerQuotaField::Missing);
    let legacy = sandbox_owner_quota_decode(OwnerQuotaField::Present {
        fields: 2,
        revision: Some(1),
        limit: OwnerQuotaLimitField::Integer(0),
    });
    let extra = sandbox_owner_quota_decode(OwnerQuotaField::Present {
        fields: 3,
        revision: Some(1),
        limit: OwnerQuotaLimitField::Cleared,
    });
    let large = sandbox_owner_quota_decode(OwnerQuotaField::Present {
        fields: 2,
        revision: Some(1),
        limit: OwnerQuotaLimitField::Integer(65_536),
    });
    assert(extra is None); // checks sandbox_owner_quota_decode_rule as sandbox_owner_quota_decode with check_sandbox_owner_quota_decode in sandbox_owner_quota::sandbox_quotas_refuse_corrupt_or_unknown_values_instead_of_using_defaults
    assert(absent is Some && absent->0.revision == 0 && absent->0.limit is None);
    assert(legacy is Some && legacy->0.revision == 1 && legacy->0.limit == Some(0));
    assert(large is None);
}

fn check_sandbox_owner_quota_write() {
    let maximum = 9_007_199_254_740_991u64;
    let stale = sandbox_owner_quota_write(7, maximum);
    let exhausted = sandbox_owner_quota_write(maximum, maximum);
    let first = sandbox_owner_quota_write(0, 0);
    let existing = sandbox_owner_quota_write(1, 1);
    assert(stale matches OwnerQuotaWrite::Conflict {actual} && actual == 7); // checks sandbox_owner_quota_write_rule as sandbox_owner_quota_write with check_sandbox_owner_quota_write in sandbox_owner_quota::quota_writes_keep_conflict_precedence_and_the_first_fence
    assert(exhausted is Exhausted);
    assert(first matches OwnerQuotaWrite::First {revision} && revision == 1);
    assert(existing matches OwnerQuotaWrite::Existing {old_revision, revision} && old_revision == 1 && revision == 2);
}

fn check_sandbox_owner_quota_read_cohort() {
    let skip = sandbox_owner_quota_read_cohort(None);
    let read = sandbox_owner_quota_read_cohort(Some(2));
    assert(!skip); // checks sandbox_owner_quota_read_cohort_rule as sandbox_owner_quota_read_cohort with check_sandbox_owner_quota_read_cohort in sandbox_owner_quota::public_cohort_is_only_read_for_a_configured_limit
    assert(read);
}

fn check_sandbox_owner_quota_public_limit() {
    let existing = sandbox_owner_quota_public_limit(Some(2), false);
    let public = sandbox_owner_quota_public_limit(Some(2), true);
    let absent = sandbox_owner_quota_public_limit(None, true);
    assert(existing is None); // checks sandbox_owner_quota_public_limit_rule as sandbox_owner_quota_public_limit with check_sandbox_owner_quota_public_limit in sandbox_owner_quota::only_a_public_owner_receives_the_configured_limit
    assert(public == Some(2) && absent is None);
}

}
