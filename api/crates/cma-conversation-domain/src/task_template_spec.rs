use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn task_template_kind_rule(id: &str, version: u32, kind: TaskTemplateKind) -> bool {
    let common = 1 <= version <= 2;
    let available = common || (version == 3 && id@ == "website"@);
    match kind {
        TaskTemplateKind::UnsupportedVersion => !available,
        TaskTemplateKind::UnknownTemplate => common && id@ != "research"@ && id@ != "spreadsheet"@
            && id@ != "document"@ && id@ != "website"@ && id@ != "code"@,
        TaskTemplateKind::Research => common && id@ == "research"@,
        TaskTemplateKind::Spreadsheet => common && id@ == "spreadsheet"@,
        TaskTemplateKind::Document => common && id@ == "document"@,
        TaskTemplateKind::Website => available && id@ == "website"@,
        TaskTemplateKind::Code => common && id@ == "code"@,
    }
}

pub open spec fn task_template_field_rule(value: &str, placeholder: &str, limit: usize, result: TaskTemplateField) -> bool {
    let content = value@.len() > 0;
    let filled = value@ != placeholder@;
    let bounded = value.spec_bytes().len() <= limit;
    match result {
        TaskTemplateField::Missing => !content,
        TaskTemplateField::Placeholder => content && !filled,
        TaskTemplateField::TooLarge => content && filled && !bounded,
        TaskTemplateField::Accepted => content && filled && bounded,
    }
}

pub open spec fn task_template_message_limit_rule(message: &str, limit: usize, fits: bool) -> bool {
    fits <==> limit as int >= message.spec_bytes().len()
}

pub open spec fn task_template_code_period_rule(behavior: &str, needs: bool) -> bool {
    let characters = behavior@;
    let terminal = characters.len() > 0 && match characters.last() {
        '.' | '?' | '!' | '。' | '？' | '！' => true,
        _ => false,
    };
    needs == !terminal
}

} // verus!
