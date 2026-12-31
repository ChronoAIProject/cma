use cma_runtime::mutation_subject::*;
use vstd::prelude::*;

verus! {

pub fn check_ordinary_mutation_subject(left: MutationSubject<'_>, right: MutationSubject<'_>) {
    let same = same_ordinary_mutation_subject(left, right);
    assert(same && left is OpenAgent ==> right is OpenAgent); // checks ordinary_mutation_subject_rule with mutation_subject_client::check_ordinary_mutation_subject in mutation_subject::ordinary_mutation_subject_retains_each_field_and_tag
    let open = MutationSubject::OpenAgent { agent: "a", cwd: "c", home: "h" };
    let close = MutationSubject::CloseAgent { agent: "a" };
    let exact = same_ordinary_mutation_subject(open, open);
    let distinct = same_ordinary_mutation_subject(open, close);
    let skill = same_ordinary_mutation_subject(MutationSubject::InstallAgentSkill, MutationSubject::InstallAgentSkill);
    assert(exact && !distinct && !skill);
}

pub fn check_mutation_subject_operation(subject: MutationSubject<'_>) {
    let operation = mutation_subject_operation(subject);
    assert(subject is OpenAgent ==> operation is AgentOpen); // checks mutation_subject_operation_rule with mutation_subject_client::check_mutation_subject_operation in mutation_subject::mutation_unknown_outcome_classifies_open_close_and_other
    assert(subject is CloseAgent ==> operation is AgentClose);
    let runtime = mutation_subject_operation(MutationSubject::InstallAgentSkill);
    let open = mutation_subject_operation(MutationSubject::OpenAgent { agent: "a", cwd: "c", home: "h" });
    let close = mutation_subject_operation(MutationSubject::CloseAgent { agent: "a" });
    assert(runtime is RuntimeMutation && open is AgentOpen && close is AgentClose);
}

}
