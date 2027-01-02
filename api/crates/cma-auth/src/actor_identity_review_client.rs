use super::*;

verus! {

#[allow(dead_code)]
fn check_retained_subject(left: &SubjectId, right: &SubjectId) {
    let absent = same_subject(None, None);
    let one_sided = same_subject(Some(left), None);
    let reversed = same_subject(None, Some(right));
    let matched = same_subject(Some(left), Some(right));
    assert(absent && !one_sided && !reversed && matched == (left.0@ =~= right.0@)); // checks retained_subject_agrees_result as retained_subject_agrees with check_retained_subject in active_actor_grants_preserve_identity_and_scope
}

#[allow(dead_code)]
fn check_retained_incarnation(left: &str, right: &str) {
    let absent = same_optional_text(None, None);
    let one_sided = same_optional_text(Some(left), None);
    let reversed = same_optional_text(None, Some(right));
    let matched = same_optional_text(Some(left), Some(right));
    assert(absent && !one_sided && !reversed && matched == (left@ =~= right@)); // checks optional_text_agrees_result as optional_text_agrees with check_retained_incarnation in active_actor_grants_preserve_identity_and_scope
}

}
