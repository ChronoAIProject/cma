use cma_sandbox_adapter::permanent_custody::bucket_policy::{
    custody_bucket_allowed, CustodyBucketObservation,
};
use vstd::prelude::*;

verus! {

pub fn check_custody_bucket_fields(
    observation: CustodyBucketObservation<'_>, bucket: &str, operation: &str,
) {
    proof {
        reveal_strlit("enforced");
    }
    let ghost refused = observation.operation@ != operation@ || observation.name@ != bucket@
        || (observation.lifecycle_rules != None && observation.lifecycle_rules != Some(Some(0))) || observation.default_hold != Some(true)
        || observation.prevention@ != "enforced"@ || observation.uniform_access != Some(true)
        || observation.encryption_key_present || observation.metageneration == 0;
    let allowed = custody_bucket_allowed(observation, bucket, operation);
    assert(allowed == !refused); // checks custody_bucket_rule with check_custody_bucket_fields in permanent_custody::tests::bucket_policy_refuses_before_iam_read_and_preserves_generation
}

fn bucket_example(metageneration: u64, lifecycle_rules: Option<Option<usize>>) -> (ret: CustodyBucketObservation<'static>)
    ensures
        ret.name@ == "archive-fixture"@, ret.operation@ == "original"@,
        ret.default_hold == Some(true), ret.uniform_access == Some(true),
        ret.prevention@ == "enforced"@, !ret.encryption_key_present,
        ret.lifecycle_rules == lifecycle_rules, ret.metageneration == metageneration,
{
    CustodyBucketObservation {
        name: "archive-fixture",
        operation: "original",
        default_hold: Some(true),
        uniform_access: Some(true),
        prevention: "enforced",
        encryption_key_present: false,
        lifecycle_rules,
        metageneration,
    }
}

pub fn check_custody_bucket_examples() {
    let exact = custody_bucket_allowed(bucket_example(1, Some(Some(0))), "archive-fixture", "original");
    let zero = custody_bucket_allowed(bucket_example(0, None), "archive-fixture", "original");
    let expires = custody_bucket_allowed(bucket_example(1, Some(Some(1))), "archive-fixture", "original");
    assert(exact && !zero && !expires);
}

pub fn check_custody_bucket_name(name: &[u8]) {
    use cma_sandbox_adapter::permanent_custody::bucket_policy::custody_bucket_name_valid;

    let accepted = custody_bucket_name_valid(name);
    let ghost illegal_byte = exists |i: int| 0 <= i < name.len() && {
        let byte = #[trigger] name@[i];
        (byte < 48 || byte > 57) && (byte < 97 || byte > 122) && byte != 45
    };
    let ghost refused = name.len() < 3 || name.len() > 63 || illegal_byte
        || (name.len() > 0 && (name@[0] == 45 || name@[name.len() - 1] == 45));
    assert(!accepted == refused); // checks custody_bucket_name_rule with check_custody_bucket_name in permanent_custody::custody_constructor_requires_exact_bucket_name_boundaries

    let min_name = [97u8, 45u8, 48u8];
    let short_name = [97u8, 48u8];
    let leading_name = [45u8, 97u8, 48u8];
    let trailing_name = [97u8, 48u8, 45u8];
    let uppercase_name = [65u8, 97u8, 48u8];
    let minimum = custody_bucket_name_valid(&min_name);
    let short = custody_bucket_name_valid(&short_name);
    let leading = custody_bucket_name_valid(&leading_name);
    let trailing = custody_bucket_name_valid(&trailing_name);
    let uppercase = custody_bucket_name_valid(&uppercase_name);
    proof {
        let minimum_bytes = min_name@;
        assert(minimum_bytes =~= seq![97u8, 45u8, 48u8]);
        assert forall |i: int| 0 <= i < minimum_bytes.len() implies {
            let byte = #[trigger] minimum_bytes[i];
            48 <= byte <= 57 || 97 <= byte <= 122 || byte == 45
        } by { assert(i == 0 || i == 1 || i == 2); };
        assert(short_name@ =~= seq![97u8, 48u8]);
        assert(leading_name@ =~= seq![45u8, 97u8, 48u8]);
        assert(trailing_name@ =~= seq![97u8, 48u8, 45u8]);
        assert(uppercase_name@ =~= seq![65u8, 97u8, 48u8]);
    }
    assert(minimum);
    assert(!short && !leading && !trailing && !uppercase);
}

}
