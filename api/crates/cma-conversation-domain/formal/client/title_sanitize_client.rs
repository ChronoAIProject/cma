use cma_conversation_domain::{
    is_decorative_symbol, is_ornament, is_wrapper_pair, title_has_visible_text,
};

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

} // verus!
