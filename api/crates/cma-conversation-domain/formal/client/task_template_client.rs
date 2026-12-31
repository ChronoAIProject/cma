use cma_conversation_domain::task_template::{
    task_template_code_needs_period, task_template_field, task_template_kind,
    task_template_field_known, task_template_message_fits, task_template_schema, TaskTemplateField,
    TaskTemplateKind,
};

verus! {

pub fn check_template_kind(id: &str, version: u32) {
    let kind = task_template_kind(id, version);
    let website = task_template_kind("website", 3);
    let wrong_version = task_template_kind("research", 3);
    let unknown = task_template_kind("unknown", 2);
    let wrong_version_first = task_template_kind("unknown", 4);
    let code = task_template_kind("code", 2);
    proof {
        reveal_strlit("website"); reveal_strlit("research"); reveal_strlit("unknown");
        reveal_strlit("spreadsheet"); reveal_strlit("document"); reveal_strlit("code");
    }
    assert((version == 3 && !(kind is UnsupportedVersion) ==> kind is WebsiteStandalone && id@ == "website"@) && website is WebsiteStandalone && wrong_version is UnsupportedVersion && unknown is UnknownTemplate && wrong_version_first is UnsupportedVersion && code is CodeStructured); // checks task_template_kind_rule with check_template_kind in task_template::task_template_version_precedes_template_identity
}

pub fn check_template_schema() {
    let document = task_template_schema(TaskTemplateKind::Document);
    let code = task_template_schema(TaskTemplateKind::CodeStructured);
    let unknown = task_template_schema(TaskTemplateKind::UnknownTemplate);
    assert(document@ =~= seq![("type", "[type of document]"), ("subject", "[subject]"), ("audience", "[audience]")] && code@ =~= seq![("language", "[language]"), ("behavior", "[does what]")] && unknown@.len() == 0); // checks task_template_schema_rule with check_template_schema in task_template::template_schema_checks_keys_before_required_values
}

pub fn check_template_field_known() {
    let schema = task_template_schema(TaskTemplateKind::Research);
    let topic = task_template_field_known("topic", schema);
    let placeholder = task_template_field_known("[topic]", schema);
    let empty = task_template_field_known("topic", &[]);
    proof {
        reveal_strlit("topic");
        reveal_strlit("[topic]");
        assert(schema@.len() == 1);
        assert(schema@[0].0@ == "topic"@);
    }
    assert(topic && !placeholder && !empty); // checks task_template_field_known_rule with check_template_field_known in task_template::template_schema_checks_keys_before_required_values
}

pub fn check_template_field(value: &str, placeholder: &str, limit: usize) {
    let decision = task_template_field(value, placeholder, limit);
    let empty = task_template_field("", "", 0);
    let unfilled = task_template_field("[topic]", "[topic]", 0);
    let fits = task_template_field("é", "[topic]", 2);
    let spills = task_template_field("é", "[topic]", 1);
    proof {
        reveal_strlit(""); reveal_strlit("[topic]"); reveal_strlit("é");
        assert("é"@ =~= seq!['é']);
        assert(vstd::utf8::encode_utf8(seq!['é']).len() == 2) by (compute);
        assert("é".spec_bytes().len() == 2);
    }
    assert((decision is Accepted ==> value@.len() > 0 && value@ != placeholder@ && value.spec_bytes().len() <= limit) && empty is Missing && unfilled is Placeholder && fits is Accepted && spills is TooLarge); // checks task_template_field_rule with check_template_field in task_template::template_fields_preserve_refusal_order_and_utf8_bounds
}

pub fn check_template_message_limit(message: &str, limit: usize) {
    let observed = task_template_message_fits(message, limit);
    let exact = task_template_message_fits("é", 2);
    let excess = task_template_message_fits("é", 1);
    proof {
        reveal_strlit("é");
        assert("é"@ =~= seq!['é']);
        assert(vstd::utf8::encode_utf8(seq!['é']).len() == 2) by (compute);
        assert("é".spec_bytes().len() == 2);
    }
    assert(observed == (message.spec_bytes().len() <= limit) && exact && !excess); // checks task_template_message_limit_rule with check_template_message_limit in task_template::template_fields_preserve_refusal_order_and_utf8_bounds
}

pub fn check_template_code_period(behavior: &str) {
    let observed = task_template_code_needs_period(behavior);
    let append = task_template_code_needs_period("x");
    let preserve = task_template_code_needs_period("！");
    proof {
        reveal_strlit("x");
        reveal_strlit("！");
        assert("x"@ =~= seq!['x']);
        assert("！"@ =~= seq!['！']);
    }
    let ghost preserves_question = behavior@.len() > 0 && behavior@.last() == '?';
    assert((preserves_question ==> !observed) && append && !preserve); // checks task_template_code_period_rule with check_template_code_period in task_template::code_template_adds_only_missing_terminal_punctuation
}

} // verus!
