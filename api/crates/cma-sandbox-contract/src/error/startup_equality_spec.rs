verus! {

#[verifier::prophetic]
pub open spec fn startup_probe_answer_unique<F: FnOnce() -> bool>(same_probe: F) -> bool {
    !(same_probe.ensures((), true) && same_probe.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn startup_evidence_equality_rule<F: FnOnce() -> bool>(
    class: RuntimeStartupFailureClass,
    other_class: RuntimeStartupFailureClass,
    consecutive: u32,
    other_consecutive: u32,
    same_probe: F,
    result: bool,
) -> bool {
    if class == other_class && consecutive == other_consecutive {
        same_probe.ensures((), result)
    } else {
        !result
    }
}

}
