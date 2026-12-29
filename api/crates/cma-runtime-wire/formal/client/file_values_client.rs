use cma_runtime_wire::agent_filesystem::{
    file_identity_rule,
    file_value_proofs::{
        control_free, file_control_free_rule, file_path_value_rule, file_rename_value_rule,
        file_leaf_nonblank, file_slash_spelling_rule, last_file_slash, path_value, rename_value,
        strict_slash_spelling, PlatformPath,
    },
    valid_identity,
};

verus! {

spec fn has_file_control(text: Seq<char>) -> bool {
    exists |i: int| 0 <= i < text.len() && {
        let code = (#[trigger] text[i]) as u32;
        code <= 31 || 126 < code < 160
    }
}

pub fn check_file_control_free(value: &str) {
    let actual = control_free(value);
    assert(actual == !has_file_control(value@)); // checks file_control_free_rule with check_file_control_free in file_values::file_identity_uses_utf8_bytes_and_exact_character_classes
}

proof fn file_control_literal_edges() {
    let text = seq!['~', '\u{a0}', '\u{200b}'];
    assert(file_control_free_rule(text));
    {
        let invalid = text.push('\u{1f}');
        assert(invalid[3] == '\u{1f}');
        assert(!file_control_free_rule(invalid));
    }
    {
        let invalid = text.push('\u{7f}');
        assert(invalid[3] == '\u{7f}');
        assert(!file_control_free_rule(invalid));
    }
    {
        let invalid = text.push('\u{9f}');
        assert(invalid[3] == '\u{9f}');
        assert(!file_control_free_rule(invalid));
    }
}

pub fn check_file_identity(sandbox: &str, generation: u64, boot: &str) {
    let actual = valid_identity(sandbox, generation, boot);
    let ghost id = sandbox.spec_bytes();
    let ghost digits = boot.spec_bytes();
    let ghost invalid_digit = exists |i: int| 0 <= i < digits.len() && {
        let digit = #[trigger] digits[i];
        digit < b'0' || b'9' < digit < b'A' || b'F' < digit < b'a' || b'f' < digit
    };
    let ghost refused = id.len() == 0 || id.len() >= 257 || has_file_control(sandbox@)
        || generation == 0 || digits.len() < 32 || digits.len() > 32 || invalid_digit;
    assert(!actual == refused); // checks file_identity_rule with check_file_identity in file_values::file_identity_uses_utf8_bytes_and_exact_character_classes
}

proof fn file_identity_literal_limits() {
    let sandbox = seq!['s'];
    let boot = Seq::new(32, |_: int| b'F');
    assert(vstd::utf8::encode_utf8(seq!['s']).len() == 1) by (compute);
    assert(file_identity_rule(sandbox, 1, boot));
    assert(!file_identity_rule(sandbox, 0, boot));
    assert(!file_identity_rule(seq![], 1, boot));
    assert(!file_identity_rule(sandbox, 1, boot.drop_last()));
    assert(!file_identity_rule(sandbox, 1, boot.push(b'0')));
    let invalid = boot.update(31, b'G');
    assert(invalid[31] == b'G');
    assert(!file_identity_rule(sandbox, 1, invalid));
}

proof fn file_identity_byte_limits(sandbox: &str)
    requires forall |i: int| 0 <= i < sandbox@.len() ==> #[trigger] sandbox@[i] == 'a',
{
    let boot = Seq::new(32, |_: int| b'0');
    assert(sandbox.spec_bytes().len() == 256 ==> file_identity_rule(sandbox@, u64::MAX, boot));
    assert(sandbox.spec_bytes().len() == 257 ==> !file_identity_rule(sandbox@, 1, boot));
}

spec fn file_path_input_rejected(bytes: Seq<u8>) -> bool {
    bytes.len() >= 1025 || exists |i: int| 0 <= i < bytes.len()
        && (#[trigger] bytes[i] == 0 || bytes[i] == 92)
}

pub fn check_file_path_value(bytes: &[u8], observation: PlatformPath) {
    let ghost rejected = file_path_input_rejected(bytes@);
    let probe = || -> (observed: PlatformPath)
        requires bytes@.len() > 0 && !file_path_input_rejected(bytes@)
        ensures observed == observation
    { observation };
    let actual = path_value(bytes, probe);
    let ghost spelling_preserved = match observation {
        PlatformPath::RelativeNormal { unchanged } => unchanged,
        _ => false,
    };
    let ghost expected = if rejected {
        false
    } else {
        bytes@.len() == 0 || spelling_preserved
    };
    assert(actual == expected) by { // checks file_path_value_rule with check_file_path_value in file_values::file_path_preserves_platform_components_and_raw_utf8_limit
        if !rejected && bytes@.len() > 0 {
            assert forall |observed: PlatformPath| #[trigger] probe.ensures((), observed)
                implies observed == observation by {};
        }
    };
}

pub fn file_path_literal_limits() {
    let absolute = || -> (observed: PlatformPath) ensures observed is Absolute {
        PlatformPath::Absolute
    };
    let relative = || -> (observed: PlatformPath)
        ensures matches!(observed, PlatformPath::RelativeNormal { unchanged: true })
    { PlatformPath::RelativeNormal { unchanged: true } };
    let changed = || -> (observed: PlatformPath)
        ensures matches!(observed, PlatformPath::RelativeNormal { unchanged: false })
    { PlatformPath::RelativeNormal { unchanged: false } };
    assert(relative.ensures((), PlatformPath::RelativeNormal { unchanged: true }));
    assert(absolute.ensures((), PlatformPath::Absolute));
    assert(changed.ensures((), PlatformPath::RelativeNormal { unchanged: false }));
    let ghost limit = Seq::new(1024, |_: int| b'a');
    assert(file_path_value_rule(seq![], absolute, true));
    assert(file_path_value_rule(limit, relative, true));
    assert(file_path_value_rule(limit.push(b'a'), relative, false));
    assert(file_path_value_rule(seq![b'x', 0u8], relative, false));
    assert(file_path_value_rule(seq![b'x', b'\\'], relative, false));
    assert(file_path_value_rule(seq![b'x'], absolute, false));
    assert(file_path_value_rule(seq![b'x'], changed, false));
}

spec fn has_empty_or_dot_file_part(bytes: Seq<u8>) -> bool {
    ||| bytes.len() == 0
    ||| bytes[bytes.len() - 1] == 47
    ||| exists |i: int| 0 <= i < bytes.len() && {
        let byte = #[trigger] bytes[i];
        let begins = i == 0 || bytes[i - 1] == 47;
        let ends_after_byte = i == bytes.len() - 1 || bytes[i + 1] == 47;
        begins && (byte == 47 || byte == 46 && ends_after_byte)
    }
}

pub fn check_file_slash_spelling(bytes: &[u8]) {
    let actual = strict_slash_spelling(bytes);
    assert(actual == !has_empty_or_dot_file_part(bytes@)); // checks file_slash_spelling_rule with check_file_slash_spelling in file_values::file_rename_requires_distinct_siblings_and_valid_destination_leaf
}

proof fn file_slash_spelling_literal_edges() {
    assert(file_slash_spelling_rule(seq![b'd', b'/', b'.', b'x']));
    assert(file_slash_spelling_rule(seq![b'.', b'.']));
    assert(!file_slash_spelling_rule(seq![]));
    assert(!file_slash_spelling_rule(seq![b'.']));
    assert(!file_slash_spelling_rule(seq![b'd', b'/']));
    assert(!file_slash_spelling_rule(seq![b'd', b'/', b'/', b'x']));
    assert(!file_slash_spelling_rule(seq![b'd', b'/', b'.', b'/', b'x']));
}

pub fn check_file_rename_value(
    source: &str,
    destination: &str,
    parents: (&str, &str),
    leaf: &str,
    paths_accepted: bool,
) {
    let ghost unreachable_leaf = has_empty_or_dot_file_part(source.spec_bytes())
        || has_empty_or_dot_file_part(destination.spec_bytes())
        || parents.0@ != parents.1@ || source@ == destination@;
    let paths = || -> (accepted: bool)
        requires source.spec_bytes().len() > 0
        ensures accepted == paths_accepted
    { paths_accepted };
    let actual = rename_value(source, destination, parents, leaf, paths);
    let ghost leaf_nonblank = !is_blank_leaf(leaf@);
    let ghost refused = !paths_accepted || unreachable_leaf || !leaf_nonblank
        || leaf.spec_bytes().len() >= 256 || has_file_control(leaf@);
    assert(!actual == refused) by { // checks file_rename_value_rule with check_file_rename_value in file_values::file_rename_requires_distinct_siblings_and_valid_destination_leaf
        if source.spec_bytes().len() > 0 {
            assert forall |accepted: bool| #[trigger] paths.ensures((), accepted)
                implies accepted == paths_accepted by {};
        }
    };
}

spec fn is_blank_leaf(leaf: Seq<char>) -> bool {
    forall |index: int| 0 <= index < leaf.len() ==> (#[trigger] leaf[index]).is_whitespace()
}

pub fn check_file_leaf_nonblank(leaf: &str) {
    let valid = file_leaf_nonblank(leaf);
    assert(!valid == is_blank_leaf(leaf@)); // checks file_leaf_nonblank_rule with check_file_leaf_nonblank in file_values::file_rename_requires_distinct_siblings_and_valid_destination_leaf
}

pub fn check_last_file_slash(path: &[u8]) {
    let slash = last_file_slash(path);
    let ghost present = exists |index: int| 0 <= index < path@.len() && #[trigger] path@[index] == 47;
    let ghost valid = match slash {
        None => !present,
        Some(index) => index < path@.len() && path@[index as int] == 47
            && !(exists |later: int| index < later < path@.len() && #[trigger] path@[later] == 47),
    };
    assert(valid); // checks last_file_slash_rule with check_last_file_slash in file_values::file_rename_requires_distinct_siblings_and_valid_destination_leaf
}

}
