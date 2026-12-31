verus! {

pub open spec fn owned_identifier_text_rule(input: String, stored: String) -> bool {
    input@ == stored@
}

pub open spec fn generated_identifier_text_rule(prefix: &str, suffix: &str, result: String) -> bool {
    result@ == prefix@ + suffix@
}
// The identifier docs promise to borrow the supplied text, including empty strings.
pub open spec fn id_text(stored: &String, text: &str) -> bool {
    stored@ == text@
}

impl vstd::std_specs::cmp::PartialEqSpecImpl for SubjectId {
    open spec fn obeys_eq_spec() -> bool { true }
    open spec fn eq_spec(&self, other: &Self) -> bool { self.0@ == other.0@ }
}

impl vstd::std_specs::cmp::PartialEqSpecImpl for AgentId {
    open spec fn obeys_eq_spec() -> bool { true }
    open spec fn eq_spec(&self, other: &Self) -> bool { self.0@ == other.0@ }
}

impl vstd::std_specs::cmp::PartialEqSpecImpl for SandboxId {
    open spec fn obeys_eq_spec() -> bool { true }
    open spec fn eq_spec(&self, other: &Self) -> bool { self.0@ == other.0@ }
}
}
