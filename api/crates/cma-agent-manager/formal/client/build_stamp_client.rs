use cma_agent_manager::{
    build_git_rule, build_git_version_valid, build_http_status, build_sha_rule, build_sha_valid,
    build_stamp_text_valid, build_stamp_valid, release_core_byte, release_core_valid, release_dots,
    release_stamp_text_rule, release_suffix_valid, release_version_valid,
};
use vstd::prelude::*;

verus! {

pub fn check_sha(sha: &[u8]) {
    let valid = build_sha_valid(sha);
    let nonzero: &[u8] = &[49, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48,
        48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48, 48];
    let full = build_sha_valid(nonzero);
    let short = build_sha_valid(&[49]);
    assert(valid == (sha.len() == 40 && (forall|i: int| 0 <= i < sha.len() ==> 48 <= #[trigger] sha@[i] <= 57 || 97 <= sha@[i] <= 102) && (exists|i: int| 0 <= i < sha.len() && #[trigger] sha@[i] != 48) )); // checks build_sha_rule as build_sha_rule with build_stamp_client::check_sha in observation_boundary::build_info_wire_boundaries
    proof {
        assert(nonzero@[0] == 49);
        assert forall|i: int| 0 <= i < nonzero.len() implies 48 <= #[trigger] nonzero@[i] <= 57 by {};
    }
    assert(full && !short);
}

pub fn check_git_stamp(version: &[u8], sha: &[u8]) {
    let valid = build_git_version_valid(version, sha);
    let tag: &[u8] = &[103, 105, 116, 45, 49, 50, 51, 52, 53, 54, 55, 56, 57, 48, 97, 98];
    let matching: &[u8] = &[49, 50, 51, 52, 53, 54, 55, 56, 57, 48, 97, 98];
    let different: &[u8] = &[49, 50, 51, 52, 53, 54, 55, 56, 57, 48, 97, 99];
    let good = build_git_version_valid(tag, matching);
    let bad = build_git_version_valid(tag, different);
    assert(valid == (version.len() == 16 && sha.len() >= 12 && version@[0] == 103 && version@[1] == 105 && version@[2] == 116 && version@[3] == 45 && (forall|i: int| 0 <= i < 12 ==> #[trigger] version@[i + 4] == sha@[i]) )); // checks build_git_rule as build_git_rule with build_stamp_client::check_git_stamp in observation_boundary::build_info_wire_boundaries
    proof {
        assert(tag@.len() == 16 && matching@.len() == 12 && different@.len() == 12);
        assert(tag@[0] == 103 && tag@[1] == 105 && tag@[2] == 116 && tag@[3] == 45);
        assert forall|i: int| 0 <= i < 12 implies #[trigger] tag@[i + 4] == matching@[i] by {};
        assert(good);
        if bad {
            assert(forall|i: int| 0 <= i < 12 ==> #[trigger] tag@[i + 4] == different@[i]);
            let last = 11int;
            assert(tag@[last + 4] == different@[last]);
            assert(tag@[last + 4] == 98 && different@[last] == 99);
        }
    }
    assert(!bad);
}

pub fn check_release_core(core: &[u8]) {
    let valid = release_core_valid(core);
    let good_core: &[u8] = &[118, 49, 46, 50, 46, 51];
    let bad_core: &[u8] = &[49, 46, 46, 51];
    let good = release_core_valid(good_core);
    let bad = release_core_valid(bad_core);
    let ghost first = if core.len() > 0 && core@[0] == 118 { 1int } else { 0int };
    let ghost grammar = first < core.len() && core@[core.len() - 1] != 46
        && release_dots(core@, first, core.len() as int) == 2
        && (forall|i: int| first <= i < core.len() ==> #[trigger] release_core_byte(core@, first, i));
    assert(valid == grammar); // checks release_core_rule as release_core_rule with build_stamp_client::check_release_core in observation_boundary::build_info_wire_boundaries
    proof {
        assert(release_dots(good_core@, 1, 6) == 2) by (compute);
        assert forall|i: int| 1 <= i < 6 implies #[trigger] release_core_byte(good_core@, 1, i) by {};
        assert(!release_core_byte(bad_core@, 0, 2));
    }
    assert(good && !bad);
}

pub fn check_suffix(suffix: &[u8]) {
    let valid = release_suffix_valid(suffix);
    let good = release_suffix_valid(&[45, 65]);
    let bad = release_suffix_valid(&[43]);
    assert(valid == (suffix.len() > 0 && forall|i: int| 0 <= i < suffix.len() ==> 48 <= #[trigger] suffix@[i] <= 57 || 65 <= suffix@[i] <= 90 || 97 <= suffix@[i] <= 122 || suffix@[i] == 45 || suffix@[i] == 46 )); // checks release_suffix_rule as release_suffix_rule with build_stamp_client::check_suffix in observation_boundary::build_info_wire_boundaries
    assert(good && !bad);
}

pub fn check_release_version(core: bool, pre: Option<bool>, meta: Option<bool>) {
    let valid = release_version_valid(core, pre, meta);
    let with_meta = release_version_valid(true, None, Some(true));
    let bad = release_version_valid(true, Some(true), Some(false));
    assert(valid == (core && pre != Some(false) && meta != Some(false))); // checks release_version_rule as release_version_rule with build_stamp_client::check_release_version in observation_boundary::build_info_wire_boundaries
    assert(with_meta && !bad);
}

pub fn check_stamp(sha: bool, git: bool, release: bool) {
    let valid = build_stamp_valid(sha, git, release);
    let good = build_stamp_valid(true, true, false);
    let bad = build_stamp_valid(false, false, true);
    assert(valid == (sha && (git || release))); // checks build_stamp_rule as build_stamp_rule with build_stamp_client::check_stamp in observation_boundary::build_info_wire_boundaries
    assert(good && !bad);
}

pub fn check_stamp_text(version: &[u8], sha: &[u8]) {
    let valid = build_stamp_text_valid(version, sha);
    let ghost expected = build_sha_rule(sha@, true)
        && (build_git_rule(version@, sha@, true) || release_stamp_text_rule(version@, true));
    assert(valid == expected); // checks build_stamp_text_rule as build_stamp_text_rule with build_stamp_client::check_stamp_text in observation_boundary::build_info_wire_boundaries
}

pub fn check_http(stamped: bool) {
    let status = build_http_status(stamped);
    let ready = build_http_status(true);
    let missing = build_http_status(false);
    assert(status == if stamped { 200u16 } else { 503u16 }); // checks build_http_status_rule as build_http_status_rule with build_stamp_client::check_http in observation_boundary::build_info_wire_boundaries
    assert(ready == 200 && missing == 503);
}

}
