use cma_usage::{completeness_contract::unicode_whitespace, owner_label_verification::*};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

fn check_prefix_extension() {
    let pattern = [b'a', b'b', b'a', b'b'];
    let borders = [0usize, 0];
    proof {
        assert(pattern@ =~= seq![97u8, 98, 97, 98]);
        assert(borders@ =~= seq![0usize, 0]);
        assert(maximal_border(pattern@, 1, 0));
        assert(maximal_border(pattern@, 2, 0));
        assert(ends_with_prefix(pattern@, 2, pattern@, 2));
        assert(extension(pattern@, 2, b'a', 3));
        assert forall |k: int| 0 < k <= 3 implies !#[trigger] extension(pattern@, 2, b'X', k) by {
            assert(pattern@[k - 1] == 97 || pattern@[k - 1] == 98);
        };
    }
    let matches = extend_prefix(&pattern, &borders, 2, b'a');
    assert(matches == 3); // checks prefix_extension_rule as export_label_extend_prefix with owner_labels::check_prefix_extension in report_owner_names::public_names_trim_exact_utf8_and_redact_identifiers
    let refuses = extend_prefix(&pattern, &borders, 2, b'X');
    assert(refuses == 0);
}

fn check_border_table() {
    let pattern = [b'a', b'b', b'a', b'b'];
    let borders = build_borders(&pattern);
    assert(borders@.len() == 4); // checks border_build_rule as export_label_build_borders with owner_labels::check_border_table in report_owner_names::public_names_trim_exact_utf8_and_redact_identifiers
    assert(pattern@ =~= seq![97u8, 98, 97, 98]);
    proof {
        assert(border(pattern@, 4, 2));
        assert(!border(pattern@, 4, 3));
        assert(maximal_border(pattern@, 4, borders@[3] as int));
    }
    assert(borders@[3] == 2);
    let empty = build_borders(&[]);
    assert(empty@.len() == 0);
}

fn check_literal_suffix() {
    let text = [b'a', b'b', b'a', b'b', b'a'];
    let suffix = [b'a', b'b', b'a'];
    let different = [b'A', b'B', b'A'];
    assert(text@ =~= seq![97u8, 98, 97, 98, 97]);
    assert(suffix@ =~= seq![97u8, 98, 97]);
    assert(ends_with_prefix(text@, 5, suffix@, 3));
    let found = has_substring(&text, &suffix);
    assert(found);
    assert(different@ =~= seq![65u8, 66, 65]);
    assert forall |end: int| 0 <= end <= text@.len() implies
        !#[trigger] ends_with_prefix(text@, end, different@, 3) by {
        if end >= 3 {
            assert(text@[end - 3] == 97 || text@[end - 3] == 98);
            assert(different@[0] == 65);
        }
    };
    let refused = has_substring(&text, &different);
    assert(!refused); // checks literal_result as export_owner_label_literal with owner_labels::check_literal_suffix in report_owner_names::public_names_trim_exact_utf8_and_redact_identifiers
}

fn check_hex_bytes() {
    let accepted = ascii_hex(b'f');
    assert(accepted);
    let rejected = ascii_hex(b'g');
    assert(!rejected); // checks label_hex_rule as export_label_hex with owner_labels::check_hex_bytes in report_owner_names::public_names_trim_exact_utf8_and_redact_identifiers
}

fn check_uuid_delimiter() {
    let accepted = uuid_delimiter(23);
    assert(accepted);
    let rejected = uuid_delimiter(22);
    assert(!rejected); // checks label_uuid_delimiter_rule as export_label_uuid_delimiter with owner_labels::check_uuid_delimiter in report_owner_names::public_names_trim_exact_utf8_and_redact_identifiers
}

proof fn reject_uuid_byte(text: Seq<u8>, offset: int, position: int)
    requires 0 <= position < 36, !uuid_byte(text[offset + position], position),
    ensures !uuid_window(text, offset),
{
    reveal(uuid_window);
    if uuid_window(text, offset) {
        assert(uuid_byte(text[offset + position], position));
    }
}

fn check_uuid_window() {
    let text = [
        b'a', b'b', b'c', b'd', b'e', b'f', b'0', b'1', b'-', b'0', b'1', b'2', b'3',
        b'-', b'A', b'D', b'E', b'F', b'-', b'4', b'5', b'6', b'7', b'-', b'a', b'b',
        b'c', b'd', b'e', b'f', b'0', b'1', b'2', b'3', b'4', b'5',
    ];
    let accepted = uuid_in_window(&text, 0);
    assert(accepted); // checks label_uuid_window_rule as export_label_uuid_window with owner_labels::check_uuid_window in report_owner_names::public_names_trim_exact_utf8_and_redact_identifiers
    let malformed = [b'a'; 36];
    let rejected = uuid_in_window(&malformed, 0);
    proof {
        assert(malformed@[8] == b'a');
        assert(!uuid_byte(malformed@[8], 8));
        reject_uuid_byte(malformed@, 0, 8);
    }
    assert(!rejected);
}

fn check_uuid_scan(text: &[u8]) {
    let accepted = has_canonical_uuid(text);
    assert(text@.len() < 36 ==> !accepted); // checks label_uuid_scan_rule as export_label_uuid_scan with owner_labels::check_uuid_scan in report_owner_names::public_names_trim_exact_utf8_and_redact_identifiers
    let empty = has_canonical_uuid(&[]);
    assert(!empty);
}

fn check_maximal_token_boundaries() {
    let text = [b'0', b'-', b'f', b'|'];
    let (end, count) = token_end(&text, 0);
    proof {
        assert(text@ =~= seq![48u8, 45, 102, 124]);
        if end < 3 {
            assert(label_token_byte(text@[end as int]));
        }
        if end > 3 {
            assert(!label_token_byte(text@[3]));
        }
        assert(end == 3);
        let part = text@.subrange(0, 3);
        assert(part =~= seq![48u8, 45, 102]);
        let pred = |byte: u8| byte == b'-';
        let first = seq![48u8];
        let second = first.push(45u8);
        Seq::<u8>::empty().lemma_filter_push(48u8, pred);
        first.lemma_filter_push(45u8, pred);
        second.lemma_filter_push(102u8, pred);
        assert(part =~= second.push(102u8));
        assert(part.filter(pred).len() == 1);
    }
    assert((end, count) == (3usize, 1usize)); // checks token_end_rule as export_label_token_end with owner_labels::check_maximal_token_boundaries in report_owner_names::public_names_trim_exact_utf8_and_redact_identifiers
    let count = token_end(&text, 4);
    assert(count == (4usize, 0usize));
}

proof fn all_hex_token_without_hyphens(bytes: Seq<u8>)
    requires forall |i: int| 0 <= i < bytes.len() ==> #[trigger] bytes[i] == 102,
    ensures bytes.filter(|byte: u8| byte == b'-').len() == 0,
    decreases bytes.len(),
{
    if bytes.len() == 0 {
        reveal(Seq::filter);
        assert(bytes.filter(|byte: u8| byte == b'-').len() == 0);
    } else {
        let prior = bytes.drop_last();
        assert forall |i: int| 0 <= i < prior.len() implies #[trigger] prior[i] == 102 by {};
        all_hex_token_without_hyphens(prior);
        assert(prior.push(bytes.last()) =~= bytes);
        assert(bytes.last() == 102);
        prior.lemma_filter_push(bytes.last(), |byte: u8| byte == b'-');
    }
}

fn check_token_scan(text: &[u8]) {
    let accepted = has_identifier_run(text);
    assert(text@.len() < 32 ==> !accepted); // checks label_token_scan_rule as export_label_token_scan with owner_labels::check_token_scan in report_owner_names::public_names_trim_exact_utf8_and_redact_identifiers
    let whole = [b'f'; 32];
    proof {
        assert forall |i: int| 0 <= i < whole@.len() implies #[trigger] whole@[i] == 102 by {};
        let token = whole@.subrange(0, 32);
        all_hex_token_without_hyphens(token);
        assert(token.filter(|byte: u8| byte == b'-').len() == 0);
        assert(identifier_token(whole@, 0, 32));
    }
    let reported = has_identifier_run(&whole);
    assert(reported);
}

fn check_identifier_marker() {
    let text = [b's', b'b', b'x', b'_'];
    proof {
        assert(text@ =~= seq![115u8, 98, 120, 95]);
        assert(ends_with_prefix(text@, 4, seq![115u8, 98, 120, 95], 4));
    }
    let detected = contains_identifier(&text);
    assert(detected); // checks identifier_result_rule as export_label_identifier with owner_labels::check_identifier_marker in report_owner_names::public_names_trim_exact_utf8_and_redact_identifiers
    let blank = contains_identifier(&[]);
    assert(!blank);
}

fn check_label_bytes() {
    let label = [b'X'];
    let subject = [b'Y'];
    let accepted = public_label_bytes(&label, &subject);
    assert(accepted);
    proof { assert(ends_with_prefix(label@, 1, label@, 1)); }
    let rejected = public_label_bytes(&label, &label);
    assert(!rejected); // checks public_label_result as export_label_bytes with owner_labels::check_label_bytes in report_owner_names::public_names_trim_exact_utf8_and_redact_identifiers
}

fn check_trimmed_utf8_bounds() {
    proof {
        use vstd::utf8::{encode_scalar, encode_utf8, encode_utf8_concat};
        reveal_strlit("\u{2003}李 Ada\u{00A0}"); reveal_strlit("\u{2003}\t");
        let text = "\u{2003}李 Ada\u{00A0}"@;
        assert(text =~= seq!['\u{2003}', '李', ' ', 'A', 'd', 'a', '\u{00A0}']);
        assert(trim_edges(text, 1, 5));
        let space = seq!['\u{2003}'];
        let han = seq!['李'];
        let ascii_space = seq![' '];
        let capital = seq!['A'];
        let middle = seq!['d'];
        let last = seq!['a'];
        reveal_with_fuel(encode_utf8, 2);
        reveal(encode_scalar);
        assert(encode_utf8(space).len() == 3);
        assert(encode_utf8(han).len() == 3);
        assert(encode_utf8(ascii_space).len() == 1);
        assert(encode_utf8(capital).len() == 1);
        assert(encode_utf8(middle).len() == 1);
        assert(encode_utf8(last).len() == 1);
        encode_utf8_concat(space, han);
        encode_utf8_concat(space + han, ascii_space);
        encode_utf8_concat(space + han + ascii_space, capital);
        encode_utf8_concat(space + han + ascii_space + capital, middle);
        encode_utf8_concat(space + han + ascii_space + capital + middle, last);
        assert(text.take(1) =~= space);
        assert(text.take(6) =~= space + han + ascii_space + capital + middle + last);
        assert(encoded_end(text, 1) == 3);
        assert(encoded_end(text, 6) == 10);
        assert(text.take(6) + text.skip(6) =~= text);
        encode_utf8_concat(text.take(6), text.skip(6));
        assert(encode_utf8(text.take(6)).len() == 10);
        assert(encode_utf8(text).len() >= 10);
        assert(exists |edges: (int, int)| #[trigger] trim_edges(text, edges.0, edges.1)
            && 3 == encoded_end(text, edges.0) && 10 == encoded_end(text, edges.1 + 1)) by {
            let edges = (1int, 5int);
            assert(trim_edges(text, edges.0, edges.1));
        };
        assert(exact_trim_bytes(text, Some((3usize, 10usize))));
    }
    let result = trim_bounds("\u{2003}李 Ada\u{00A0}");
    assert(result == Some((3usize, 10usize))); // checks exact_trim_bytes as export_label_trim with owner_labels::check_trimmed_utf8_bounds in report_owner_names::public_names_trim_exact_utf8_and_redact_identifiers
    let blank = trim_bounds("\u{2003}\t");
    assert(blank.is_none());
}

proof fn trim_result_is_unique(
    text: Seq<char>, a: Option<(usize, usize)>, b: Option<(usize, usize)>,
)
    requires exact_trim_bytes(text, a), exact_trim_bytes(text, b),
    ensures a == b,
{
    match (a, b) {
        (Some((a_start, a_end)), Some((b_start, b_end))) => {
            let x = choose |edges: (int, int)| #[trigger] trim_edges(text, edges.0, edges.1)
                && a_start as int == encoded_end(text, edges.0)
                && a_end as int == encoded_end(text, edges.1 + 1);
            let y = choose |edges: (int, int)| #[trigger] trim_edges(text, edges.0, edges.1)
                && b_start as int == encoded_end(text, edges.0)
                && b_end as int == encoded_end(text, edges.1 + 1);
            if x.0 != y.0 {
                let first = if x.0 < y.0 { x.0 } else { y.0 };
                assert(unicode_whitespace(text[first]));
                assert(!unicode_whitespace(text[first]));
            }
            if x.1 != y.1 {
                let last = if x.1 > y.1 { x.1 } else { y.1 };
                assert(unicode_whitespace(text[last]));
                assert(!unicode_whitespace(text[last]));
            }
        },
        (Some((start, end)), None) | (None, Some((start, end))) => {
            let record = choose |edges: (int, int)| #[trigger] trim_edges(text, edges.0, edges.1)
                && start as int == encoded_end(text, edges.0)
                && end as int == encoded_end(text, edges.1 + 1);
            assert(unicode_whitespace(text[record.0]));
            assert(!unicode_whitespace(text[record.0]));
        },
        (None, None) => (),
    }
}

fn check_selected_label() {
    let missing = select_public_label("y", None);
    assert(missing == None); // checks owner_label_selection as export_label_select with owner_labels::check_selected_label in report_owner_names::public_names_trim_exact_utf8_and_redact_identifiers
    let match_subject = select_public_label("x", Some("x"));
    proof {
        reveal_strlit("x");
        assert("x"@ =~= seq!['x']);
        assert(!cma_usage::completeness_contract::unicode_whitespace('x'));
        assert(trim_edges("x"@, 0, 0));
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
        reveal(vstd::utf8::encode_scalar);
        assert(vstd::utf8::encode_utf8(seq!['x']).len() == 1);
        assert(vstd::utf8::encode_utf8(Seq::<char>::empty()).len() == 0);
        assert("x"@.take(0) =~= Seq::<char>::empty());
        assert("x"@.take(1) =~= seq!['x']);
        assert(encoded_end("x"@, 0) == 0 && encoded_end("x"@, 1) == 1);
        assert(exists |edges: (int, int)| #[trigger] trim_edges("x"@, edges.0, edges.1)
            && 0 == encoded_end("x"@, edges.0) && 1 == encoded_end("x"@, edges.1 + 1)) by {
            let edges = (0int, 0int);
            assert(trim_edges("x"@, edges.0, edges.1));
        };
        assert(exact_trim_bytes("x"@, Some((0usize, 1usize))));
        if let Some(bounds) = match_subject {
            assert(publishable_label("x"@, "x", bounds.0, bounds.1));
            trim_result_is_unique("x"@, Some(bounds), Some((0usize, 1usize)));
            let original = vstd::utf8::encode_utf8("x"@);
            assert("x".spec_bytes() == original);
            assert("x".spec_bytes().subrange(0, 1) =~= original);
            assert(ends_with_prefix(original, 1, original, 1));
            assert(has_literal(original, original));
            assert(!public_label_rule(original, original));
        }
    }
    assert(match_subject == None);
}

fn check_borrowed_label(subject: &str, source: &str) {
    let selected = select_public_label(subject, Some(source));
    let accepted = public_name(subject, Some(source));
    match (selected, accepted) {
        (Some((first, end)), Some(label)) => {
            proof {
                let bounds = choose |bounds: (usize, usize)|
                    #[trigger] publishable_label(subject@, source, bounds.0, bounds.1)
                    && label.spec_bytes() == source.spec_bytes().subrange(bounds.0 as int, bounds.1 as int);
                trim_result_is_unique(source@, Some((first, end)), Some(bounds));
            }
            assert(label.spec_bytes() == source.spec_bytes().subrange(first as int, end as int)); // checks public_name_rule as export_label_borrow with owner_labels::check_borrowed_label in report_owner_names::public_names_trim_exact_utf8_and_redact_identifiers
        }
        (None, None) => (),
        (Some((first, end)), None) => {
            proof { assert(publishable_label(subject@, source, first, end)); }
            assert(false);
        }
        (None, Some(label)) => {
            proof {
                let bounds = choose |bounds: (usize, usize)|
                    #[trigger] publishable_label(subject@, source, bounds.0, bounds.1)
                    && label.spec_bytes() == source.spec_bytes().subrange(bounds.0 as int, bounds.1 as int);
                assert(publishable_label(subject@, source, bounds.0, bounds.1));
            }
            assert(false);
        }
    }
    let absent = public_name("y", None);
    assert(absent.is_none());
}

fn check_lookup_needed() {
    let empty = owner_name_lookup_needed(0);
    assert(!empty); // checks owner_name_lookup_rule as export_label_lookup with owner_labels::check_lookup_needed in report_owner_names::owner_name_lookup_keeps_the_original_deadline_and_failure_order
    let one = owner_name_lookup_needed(1);
    assert(one);
}
}
