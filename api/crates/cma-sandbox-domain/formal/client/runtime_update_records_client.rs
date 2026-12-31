use cma_sandbox_domain::runtime_update_records::valid_version;
use cma_types::resource_access::has_non_whitespace;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_retained_runtime_version(value: &str) {
    let accepted = valid_version(value);
    assert(accepted ==> forall |i: int| 0 <= i < value@.len() ==> { // checks retained_runtime_version_rule with runtime_update_records_client::check_retained_runtime_version in runtime_update_records::retained_versions_preserve_the_legacy_text_bound
        let scalar = #[trigger] value@[i];
        scalar > '\u{1f}' && (scalar < '\u{7f}' || scalar > '\u{9f}')
    });
    assert(accepted ==> value.spec_bytes().len() <= 512 && has_non_whitespace(value@));
    proof {
        reveal_strlit("v");
        reveal_strlit(" ");
        vstd::string::is_ascii_spec_bytes("v");
        assert("v"@[0] == 'v');
        assert(forall |i: int| 0 <= i < "v"@.len() ==> #[trigger] "v"@[i] == 'v');
    }
    let exact = valid_version("v");
    assert(exact);
    let blank = valid_version(" ");
    assert(!blank);
}

}
