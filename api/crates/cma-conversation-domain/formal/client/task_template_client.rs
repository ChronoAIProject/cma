use cma_conversation_domain::task_template::{task_template_field, task_template_kind, TaskTemplateField, TaskTemplateKind};
use vstd::string::StringSliceAdditionalSpecFns;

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
    assert((version == 3 && !(kind is UnsupportedVersion) ==> kind is Website && id@ == "website"@) && website is Website && wrong_version is UnsupportedVersion && unknown is UnknownTemplate && wrong_version_first is UnsupportedVersion && code is Code); // checks task_template_kind_rule with check_template_kind in task_template::task_template_version_precedes_template_identity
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

} // verus!
