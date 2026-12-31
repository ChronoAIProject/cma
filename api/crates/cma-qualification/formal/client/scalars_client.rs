use cma_qualification::proof_rules::scalars::*;
use vstd::prelude::*;

verus! {
    pub fn check_safe_integer(n: u64) {
        let result = safe_positive(n);
        assert(result == (1 <= n <= 9_007_199_254_740_991)); // checks safe_integer_rule with scalars::check_safe_integer in evidence::authority_epoch_boundaries
        let maximum = safe_positive(9_007_199_254_740_991);
        let zero = safe_positive(0);
        let large = safe_positive(9_007_199_254_740_992);
        assert(maximum && !zero && !large);
    }

    pub fn check_timestamp(n: u128) {
        let result = timestamp_value(n);
        assert(result == (n < 1_000_000_000_000_000_000_000_000_000_000)); // checks timestamp_rule with scalars::check_timestamp in evidence::scalar_wire_boundaries
        let last = timestamp_value(999_999_999_999_999_999_999_999_999_999);
        let overflow = timestamp_value(1_000_000_000_000_000_000_000_000_000_000);
        assert(last && !overflow);
    }

    pub fn check_decimal(bytes: &[u8]) {
        let result = decimal_timestamp(bytes);
        assert(result ==> 0 < bytes.len() <= 30 && (bytes.len() == 1 || bytes@[0] != b'0')); // checks decimal_rule with scalars::check_decimal in evidence::scalar_wire_boundaries
        assert(result ==> forall|i: int| 0 <= i < bytes.len() ==> 48 <= #[trigger] bytes@[i] <= 57);
        let zero = decimal_timestamp(&[b'0']);
        let padded = decimal_timestamp(&[b'0', b'2']);
        let sign = decimal_timestamp(&[b'+', b'2']);
        assert(zero && !padded && !sign);
    }

    pub fn check_hex(bytes: &[u8], length: usize) {
        let result = lower_hex(bytes, length);
        assert(result ==> bytes.len() == length && forall|i: int| 0 <= i < length ==> (48 <= #[trigger] bytes@[i] <= 57 || 97 <= bytes@[i] <= 102)); // checks hex_rule with scalars::check_hex in evidence::scalar_wire_boundaries
        let lower = lower_hex(&[b'0', b'f'], 2);
        let upper = lower_hex(&[b'0', b'F'], 2);
        let short = lower_hex(&[b'0'], 2);
        assert(lower && !upper && !short);
    }

    pub fn check_build(version: u16, declared: &[u8], running: &[u8]) {
        let result = plan_build(version, declared, running);
        assert(result ==> version == 1 && declared@ =~= running@ && running.len() == 40); // checks build_rule with scalars::check_build in transport::build_and_plan_limits
        let sha: [u8; 40] = [b'f'; 40];
        let other: [u8; 40] = [b'a'; 40];
        assert(sha@[0] == b'f' && other@[0] == b'a');
        let valid = plan_build(1, &sha, &sha);
        let mismatch = plan_build(1, &sha, &other);
        let future = plan_build(2, &sha, &sha);
        assert(valid && !mismatch && !future);
    }

    pub fn check_identifier(bytes: &[u8]) {
        let result = identifier(bytes);
        assert(result ==> 1 <= bytes.len() <= 128); // checks identifier_rule with scalars::check_identifier in evidence::artifact_and_identifier_boundaries
        let valid = identifier(&[b'0', b':', b'_', b'.', b'-']);
        let prefix = identifier(&[b'_', b'a']);
        let non_ascii = identifier(&[b'a', 128]);
        assert(valid && !prefix && !non_ascii);
    }

    pub fn check_path(bytes: &[u8]) {
        let result = artifact_path(bytes);
        assert(result ==> 1 <= bytes.len() <= 256); // checks path_rule with scalars::check_path in evidence::artifact_and_identifier_boundaries
        let valid = artifact_path(&[b'a', b'/', b'.', b'x']);
        let parent = artifact_path(&[b'a', b'/', b'.', b'.']);
        let empty = artifact_path(&[b'a', b'/', b'/']);
        assert(valid && !parent && !empty);
    }
}
