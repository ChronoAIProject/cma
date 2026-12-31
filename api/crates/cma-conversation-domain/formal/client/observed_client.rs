use cma_conversation_domain::observed_metadata::{
    is_setup_preview, replaces_description, valid_observed_description, valid_observed_directory, valid_observed_turn,
    DescriptionOrigin, PreviewedPrompt,
};
use cma_conversation_domain::projected_queue::{queue_is_projected, queued_origin_is_open, queued_source_is_certified};

verus! {

pub fn check_observed_directory() {
    let root = valid_observed_directory("/a");
    let relative = valid_observed_directory("a/");
    let empty = valid_observed_directory("");
    let control = valid_observed_directory("/\u{7f}");
    proof {
        reveal_strlit("/a");
        reveal_strlit("a/");
        reveal_strlit("");
        reveal_strlit("/\u{7f}");
        assert("/a"@ =~= seq!['/', 'a']);
        assert("a/"@ =~= seq!['a', '/']);
        assert("/\u{7f}"@ =~= seq!['/', '\u{7f}']);
        reveal_with_fuel(vstd::utf8::encode_utf8, 4);
        assert("/a".spec_bytes().len() == 2);
        assert("/\u{7f}"@[1] == '\u{7f}');
    }
    assert(root && !relative && !empty && !control); // checks observed_directory_rule with check_observed_directory in observed_metadata::a_working_directory_is_absolute
}

pub fn check_observed_description() {
    let text = valid_observed_description(" a");
    let blank = valid_observed_description(" ");
    let control = valid_observed_description("a\u{7f}");
    proof {
        reveal_strlit(" a");
        reveal_strlit(" ");
        reveal_strlit("a\u{7f}");
        assert(" a"@ =~= seq![' ', 'a']);
        assert(" "@ =~= seq![' ']);
        assert("a\u{7f}"@ =~= seq!['a', '\u{7f}']);
        assert(!'a'.is_whitespace() && ' '.is_whitespace());
        reveal_with_fuel(vstd::utf8::encode_utf8, 4);
        assert(" a".spec_bytes().len() == 2);
        assert(!(" a"@[1]).is_whitespace());
        assert("a\u{7f}"@[1] == '\u{7f}');
    }
    assert(text && !blank && !control); // checks observed_description_rule with check_observed_description in observed_metadata::a_description_is_visible_text
}

pub fn check_observed_turn() {
    let named = valid_observed_turn("a");
    let empty = valid_observed_turn("");
    let control = valid_observed_turn("a\u{7f}");
    proof {
        reveal_strlit("a");
        reveal_strlit("");
        reveal_strlit("a\u{7f}");
        assert("a"@ =~= seq!['a']);
        assert(""@ =~= seq![]);
        assert("a\u{7f}"@ =~= seq!['a', '\u{7f}']);
        reveal_with_fuel(vstd::utf8::encode_utf8, 4);
        assert("a".spec_bytes().len() == 1);
        assert("".spec_bytes().len() == 0);
        assert("a\u{7f}"@[1] == '\u{7f}');
    }
    assert(named && !empty && !control); // checks observed_turn_rule with check_observed_turn in observed_metadata::a_usage_report_names_its_turn
}

pub fn check_queued_origin() {
    let direct = queued_origin_is_open(None, false, 4);
    let queued = queued_origin_is_open(Some(3), true, 4);
    let consumed = queued_origin_is_open(Some(3), false, 4);
    let later = queued_origin_is_open(Some(4), true, 4);
    assert(direct && queued && !consumed && !later); // checks queued_origin_rule with check_queued_origin in projected_queue::a_turn_consumes_an_earlier_message_once
}

pub fn check_queued_source() {
    let certified = queued_source_is_certified(4, 4, true);
    let zero = queued_source_is_certified(0, 4, true);
    let later = queued_source_is_certified(5, 4, true);
    let other = queued_source_is_certified(4, 4, false);
    assert(certified && !zero && !later && !other); // checks queued_source_rule with check_queued_source in projected_queue::a_queued_source_lies_inside_the_log
}

pub fn check_projected_queue() {
    let rows = [1u64, 4];
    let turned = [4u64, 1];
    let same = queue_is_projected(&rows, 4, 2, 2, true);
    let full = queue_is_projected(&rows, 4, 2, 1, true);
    let missing = queue_is_projected(&rows, 4, 3, 4, true);
    let changed = queue_is_projected(&rows, 4, 2, 2, false);
    let short = queue_is_projected(&rows, 3, 2, 2, true);
    let order = queue_is_projected(&turned, 4, 2, 2, true);
    assert(rows@[0] == 1 && rows@[1] == 4 && turned@[0] == 4 && turned@[1] == 1 && same && !full && !missing && !changed && !short && !order); // checks projected_queue_rule with check_projected_queue in projected_queue::the_projection_holds_the_same_queue
}

pub fn check_replaced_description() {
    let first = replaces_description(DescriptionOrigin::Unknown, false, DescriptionOrigin::Preview);
    let setup = replaces_description(DescriptionOrigin::Preview, true, DescriptionOrigin::Preview);
    let title = replaces_description(DescriptionOrigin::Title, false, DescriptionOrigin::Title);
    let preview = replaces_description(DescriptionOrigin::Preview, false, DescriptionOrigin::Preview);
    let unknown = replaces_description(DescriptionOrigin::Title, false, DescriptionOrigin::Unknown);
    assert(first && setup && title && !preview && !unknown); // checks replaced_description_rule with check_replaced_description in observed_metadata::a_title_outlasts_every_preview
}

pub fn check_setup_preview() {
    let now = Some(PreviewedPrompt { current: true, same_text: true });
    let first = Some(PreviewedPrompt { current: false, same_text: true });
    let other = Some(PreviewedPrompt { current: false, same_text: false });
    let running = is_setup_preview(DescriptionOrigin::Preview, false, now, Some(4), Some(4));
    let opening = is_setup_preview(DescriptionOrigin::Preview, false, first, Some(4), None);
    let repeated = is_setup_preview(DescriptionOrigin::Preview, true, None, None, None);
    let later = is_setup_preview(DescriptionOrigin::Preview, true, now, Some(4), Some(5));
    let text = is_setup_preview(DescriptionOrigin::Preview, true, other, Some(4), Some(4));
    let unstarted = is_setup_preview(DescriptionOrigin::Preview, true, first, None, None);
    let title = is_setup_preview(DescriptionOrigin::Title, true, first, Some(4), Some(4));
    assert(running && opening && repeated && !later && !text && !unstarted && !title); // checks setup_preview_rule with check_setup_preview in observed_metadata::only_the_setup_message_gives_a_setup_preview
}

}
