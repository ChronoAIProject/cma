use cma_auth::rules::{local_key_name_fields, local_key_name_offset, local_key_prefix_edges, valid_local_key_identifier};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns, utf8::{is_ascii_chars, is_ascii_chars_encode_utf8}};

verus! {

pub fn check_local_key_identifier(value: &str) {
    let valid = valid_local_key_identifier(value);
    let empty = valid_local_key_identifier("");
    let one = valid_local_key_identifier("a");
    proof {
        reveal_strlit("");
        reveal_strlit("a");
        assert(""@ =~= Seq::<char>::empty());
        assert("".spec_bytes().len() == 0);
        assert("a"@ =~= seq!['a']);
        assert(is_ascii_chars("a"@));
        is_ascii_chars_encode_utf8("a"@);
        assert("a".spec_bytes() =~= seq![97u8]);
    }
    assert((valid ==> 1 <= value.spec_bytes().len() <= 128) && !empty && one); // checks local_key_identifier_rule with local_key_name_client::check_local_key_identifier in local_key_name::local_id_uses_its_original_length_and_alphabet
}

pub fn check_local_key_fields(deployment: &str, id: &str) {
    let fields = local_key_name_fields(deployment, id);
    let invalid = local_key_name_fields("", id);
    let valid = local_key_name_fields("a", "b");
    proof {
        reveal_strlit("");
        reveal_strlit("a");
        reveal_strlit("b");
        assert(""@ =~= Seq::<char>::empty());
        assert("".spec_bytes().len() == 0);
        assert("a"@ =~= seq!['a']);
        assert("b"@ =~= seq!['b']);
        assert(is_ascii_chars("a"@) && is_ascii_chars("b"@));
        is_ascii_chars_encode_utf8("a"@);
        is_ascii_chars_encode_utf8("b"@);
        assert("a".spec_bytes() =~= seq![97u8]);
        assert("b".spec_bytes() =~= seq![98u8]);
    }
    assert((fields matches Some((original, credential)) ==> original@ == deployment@
        && credential@ == id@) && invalid is None && valid is Some); // checks local_key_name_fields_rule with local_key_name_client::check_local_key_fields in local_key_name::local_name_carries_the_exact_valid_fields
}

pub fn check_local_key_prefix(name: &[u8], deployment: &[u8]) {
    let offset = local_key_name_offset(name, deployment);
    let matching: &[u8] = &[99, 109, 97, 58, 100, 58, 120];
    let different: &[u8] = &[99, 109, 97, 58, 122, 58, 120];
    let deployment_name: &[u8] = &[100];
    let exact = local_key_name_offset(matching, deployment_name);
    let other = local_key_name_offset(different, deployment_name);
    proof {
        assert(matching@ =~= seq![99u8, 109, 97, 58, 100, 58, 120]);
        assert(different@ =~= seq![99u8, 109, 97, 58, 122, 58, 120]);
        assert(deployment_name@ =~= seq![100u8]);
        assert(different@[4] != deployment_name@[0]);
        assert(local_key_prefix_edges(matching@, deployment_name@));
        let same_prefix = forall|i: int| 0 <= i < deployment_name@.len()
            ==> #[trigger] different@[i + 4] == deployment_name@[i];
        assert(!same_prefix) by {
            if same_prefix {
                assert(0 < deployment_name@.len());
                assert(different@[0int + 4] == deployment_name@[0]);
            }
        }
        assert forall|i: int| 0 <= i < deployment_name@.len()
            implies #[trigger] matching@[i + 4] == deployment_name@[i] by {
            assert(i == 0);
        }
    }
    assert((offset matches Some(index) ==> index == 5 + deployment@.len() && index <= name@.len())
        && exact == Some(6usize) && other is None); // checks local_key_name_prefix_rule with local_key_name_client::check_local_key_prefix in local_key_name::lookup_requires_the_original_deployment_prefix
}

}
