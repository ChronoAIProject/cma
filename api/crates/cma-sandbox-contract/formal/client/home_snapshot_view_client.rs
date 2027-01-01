use cma_sandbox_contract::home_snapshot_view::checks::check_receipt;
use cma_sandbox_contract::home_snapshot_view::checks::{snapshot_view_has_one_answer, home_snapshot_view_rule};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_snapshot_view_receipt(digest: &str, volume: &str, source: &str, generation: &str)
    requires
        digest.spec_bytes().len() >= 52,
        volume.spec_bytes().len() == 61,
        volume.spec_bytes().take(9) == seq![99u8, 109, 97, 45, 118, 105, 101, 119, 45],
        volume.spec_bytes().skip(9) == digest.spec_bytes().take(52),
        volume@ != source@,
        generation.spec_bytes().len() <= 253,
{
    let source_collision = check_receipt(
        digest, digest, volume, volume, generation,
        |_: &str| -> (valid: bool) ensures valid { true },
    );
    assert(!source_collision); // checks home_snapshot_view_rule with check_snapshot_view_receipt in home_snapshot_view::snapshot_view_checks_the_original_digest_name_and_generation
    proof {
        let prefix = seq![99u8, 109, 97, 45, 118, 105, 101, 119, 45];
        let observed = volume.spec_bytes();
        let expected = digest.spec_bytes();
        assert forall |i: int| 0 <= i < 9 implies observed[i] == #[trigger] prefix[i] by {
            assert(observed.take(9)[i] == observed[i]);
        };
        assert forall |i: int| 0 <= i < 52 implies #[trigger] observed[9 + i] == expected[i] by {
            assert(observed.skip(9)[i] == observed[9 + i]);
            assert(expected.take(52)[i] == expected[i]);
        };
    }
    let exact = check_receipt(
        digest, digest, volume, source, generation,
        |_: &str| -> (valid: bool) ensures valid { true },
    );
    assert(exact);
}

#[verifier::prophetic]
proof fn home_snapshot_view_receipt_has_one_answer<'a, F: FnOnce(&'a str) -> bool>(
    digest: &str, expected: &str, volume: &str, source: &str, generation: &'a str, valid_generation: F, one: bool, other: bool,
)
    requires
        snapshot_view_has_one_answer(digest, expected, volume, source, generation, valid_generation),
        home_snapshot_view_rule(digest, expected, volume, source, generation, valid_generation, one),
        home_snapshot_view_rule(digest, expected, volume, source, generation, valid_generation, other),
    ensures
        one == other,
{
}

}
