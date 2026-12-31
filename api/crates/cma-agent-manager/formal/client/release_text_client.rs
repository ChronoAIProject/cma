use cma_agent_manager::{first_release_delimiter, release_delimiter_at, release_dots, release_fields, release_stamp_text_valid};
use vstd::prelude::*;

verus! {

pub fn check_delimiter(text: &[u8], delimiter: u8) {
    let (head, tail) = first_release_delimiter(text, delimiter);
    proof {
        if let Some(rest) = tail {
            let cut = head@.len() as int;
            if release_delimiter_at(text@, delimiter, cut) && rest@ == text@.skip(cut + 1) {
                assert(text@ =~= head@ + seq![delimiter] + rest@);
                assert(!head@.contains(delimiter)) by {
                    if head@.contains(delimiter) {
                        let i = choose|i: int| 0 <= i < head@.len() && #[trigger] head@[i] == delimiter;
                        assert(text@[i] == delimiter);
                    }
                };
            }
        }
    }
    let ghost claim = match tail {
        None => head@ == text@ && !text@.contains(delimiter),
        Some(rest) => text@ == head@ + seq![delimiter] + rest@
            && !head@.contains(delimiter),
    };
    assert(claim); // checks release_delimiter_rule as release_delimiter_rule with release_text_client::check_delimiter in observation_boundary::build_info_wire_boundaries
    let example: &[u8] = &[1, 2, 2, 3];
    let (head, tail) = first_release_delimiter(example, 2);
    assert(example@ =~= seq![1u8, 2, 2, 3]);
    assert(head@.len() == 1 && head@[0] == 1 && tail is Some && tail->0@.len() == 2);
}

pub fn check_release_text() {
    let core: &[u8] = &[49, 46, 50, 46, 51];
    let with_pre: &[u8] = &[49, 46, 50, 46, 51, 45, 97];
    let with_empty_meta: &[u8] = &[49, 46, 50, 46, 51, 43];
    let valid = release_stamp_text_valid(core);
    let prerelease = release_stamp_text_valid(with_pre);
    let empty_metadata = release_stamp_text_valid(with_empty_meta);
    proof {
        reveal_with_fuel(release_dots, 7);
        assert(core@ =~= seq![49u8, 46, 50, 46, 51]);
        assert(with_pre@ =~= core@ + seq![45u8, 97]);
        assert(with_empty_meta@ =~= core@.push(43));
        assert(release_fields(core@, 43, core@, None));
        assert(release_fields(core@, 45, core@, None));
        assert(release_fields(with_pre@, 43, with_pre@, None));
        assert(with_pre@[core@.len() as int] == 45);
        assert(with_pre@.take(core@.len() as int) =~= core@);
        assert(with_pre@.skip(core@.len() as int + 1) =~= seq![97u8]);
        assert forall|i: int| 0 <= i < core@.len() implies #[trigger] with_pre@[i] != 45 by {
            assert(with_pre@[i] == core@[i]);
        };
        assert(release_fields(with_pre@, 45, core@, Some(seq![97u8])));
        if empty_metadata {
            let (release, candidate, pre, meta) = choose|release: Seq<u8>, candidate: Seq<u8>,
                pre: Option<Seq<u8>>, meta: Option<Seq<u8>>|
                #![trigger release_fields(with_empty_meta@, 43, release, meta), release_fields(release, 45, candidate, pre)]
                release_fields(with_empty_meta@, 43, release, meta)
                && release_fields(release, 45, candidate, pre)
                && (meta is None || meta->0.len() > 0);
            if release_fields(with_empty_meta@, 43, release, meta) {
                assert(meta is Some);
                if release.len() < core@.len() {
                    assert(with_empty_meta@[release.len() as int] != 43);
                } else if release.len() > core@.len() {
                    assert(with_empty_meta@[core@.len() as int] != 43);
                }
                assert(meta->0.len() == 0);
            }
        }
    }
    assert(valid && prerelease && !empty_metadata); // checks release_stamp_text_rule as release_stamp_text_rule with release_text_client::check_release_text in observation_boundary::build_info_wire_boundaries
}
}
