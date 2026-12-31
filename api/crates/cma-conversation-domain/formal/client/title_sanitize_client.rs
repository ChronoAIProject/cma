use cma_conversation_domain::{
    is_decorative_symbol, is_ornament, is_wrapper_pair, title_has_visible_text,
};

use cma_conversation_domain::{title_line_break, title_control, title_hash, title_stable, title_markdown_prefix, title_markdown_suffix, title_wrapper_bounds};

verus! {

pub fn check_title_wrapper_pair(first: char, last: char) {
    let observed = is_wrapper_pair(first, last);
    let bracket = is_wrapper_pair('[', ']');
    let reversed = is_wrapper_pair(']', '[');
    let quoted = is_wrapper_pair('“', '”');
    let unmatched = is_wrapper_pair('“', '“');
    let decorated = is_wrapper_pair('—', '—');
    let ordinary = is_wrapper_pair('x', 'x');
    let ghost literal_pairs_match = bracket && !reversed && quoted && !unmatched && decorated && !ordinary;
    assert((observed && first == '[' ==> last == ']') && literal_pairs_match); // checks title_wrapper_pair_rule with check_title_wrapper_pair in title_sanitize::title_wrapper_pairs_match_their_exact_closing_delimiters
}

pub fn check_title_decorative_symbol(value: char) {
    let actual = is_decorative_symbol(value);
    let bullet = is_decorative_symbol('•');
    let first_star = is_decorative_symbol('★');
    let last_sparkle = is_decorative_symbol('✨');
    let outside = is_decorative_symbol('\u{2729}');
    let ordinary = is_decorative_symbol('x');
    let markup = is_decorative_symbol('#');
    assert((actual ==> value as u32 >= 0x2022 && value as u32 <= 0x2728) && bullet && first_star && last_sparkle && !outside && !ordinary && !markup); // checks title_decorative_symbol_rule with check_title_decorative_symbol in title_sanitize::title_decorations_use_the_published_symbol_set
}

pub fn check_title_ornament(value: char) {
    let actual = is_ornament(value);
    let whitespace = is_ornament(' ');
    let bullet = is_ornament('•');
    let markup = is_ornament('#');
    let content = is_ornament('界');
    let digits = is_ornament('3');
    assert((value.is_whitespace() ==> actual) && whitespace && bullet && markup && !content && !digits); // checks title_ornament_rule with check_title_ornament in title_sanitize::ornament_only_titles_have_no_visible_text
}

pub fn check_title_visible_text(value: &str) {
    let visible = title_has_visible_text(value);
    let only_markup = title_has_visible_text("#");
    let text = title_has_visible_text("界");
    let empty = title_has_visible_text("");
    proof {
        reveal_strlit("");
        reveal_strlit("#");
        reveal_strlit("界");
        assert(""@.len() == 0);
        assert("#"@ =~= seq!['#']);
        assert("界"@ =~= seq!['界']);
        assert("界"@[0] == '界');
        assert(!'界'.is_whitespace());
        assert forall |i: int| 0 <= i < "#"@.len() implies (#[trigger] "#"@[i]) == '#' by {};
    }
    assert((visible ==> value@.len() > 0) && !empty && !only_markup && text); // checks title_visible_text_rule with check_title_visible_text in title_sanitize::ornament_only_titles_have_no_visible_text
}

pub fn check_title_line_break() {
    let lf = title_line_break('\n');
    let cr = title_line_break('\r');
    let tab = title_line_break('\t');
    assert(lf && cr && !tab); // checks title_line_break_rule with check_title_line_break in title_edges::title_line_break_contract
}

pub fn check_title_control() {
    let start = title_control('\u{0000}');
    let end = title_control('\u{009f}');
    let ordinary = title_control('\u{00a0}');
    assert(start && end && !ordinary); // checks title_control_rule with check_title_control in title_edges::title_control_contract
}

pub fn check_title_hash() {
    let hash = title_hash('#');
    let ordinary = title_hash('★');
    assert(hash && !ordinary); // checks title_hash_rule with check_title_hash in title_edges::title_hash_contract
}

pub fn check_title_stable() {
    let same = title_stable("标题", "标题");
    let changed = title_stable("标题", "题");
    assert(same && !changed); // checks title_stable_rule with check_title_stable in title_edges::title_stable_contract
}

pub fn check_title_markdown_prefix() {
    let heading = title_markdown_prefix(6, Some(' '), Some('#'), Some('#'));
    let too_many = title_markdown_prefix(7, Some(' '), Some('#'), Some('#'));
    let bullet = title_markdown_prefix(0, Some('•'), Some('•'), Some(' '));
    let joined = title_markdown_prefix(0, Some('-'), Some('-'), Some('x'));
    assert(heading == Some(6) && too_many == None && bullet == Some(3) && joined == None); // checks title_markdown_prefix_rule with check_title_markdown_prefix in title_edges::title_markdown_prefix_contract
}

pub fn check_title_markdown_suffix() {
    let suffix = title_markdown_suffix(8, 3, Some(' '));
    let joined = title_markdown_suffix(8, 3, Some('x'));
    let oversize = title_markdown_suffix(2, 3, Some(' '));
    assert(suffix == Some(5) && joined == None && oversize == None); // checks title_markdown_suffix_rule with check_title_markdown_suffix in title_edges::title_markdown_suffix_contract
}

pub fn check_title_wrapper_bounds() {
    let exact = title_wrapper_bounds('“', '”', 7);
    let wrong = title_wrapper_bounds('“', ')', 7);
    let missing = title_wrapper_bounds('“', '”', 2);
    assert(exact == Some((3, 7)) && wrong == None && missing == None); // checks title_wrapper_bounds_rule with check_title_wrapper_bounds in title_edges::title_wrapper_bounds_contract
}

} // verus!
