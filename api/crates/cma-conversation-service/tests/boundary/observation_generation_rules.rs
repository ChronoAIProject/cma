use cma_conversation_service::observation_generation_rules::first_generation_cohort;

#[test]
fn observation_cohort_selects_the_first_full_match() {
    let cohort_identities = [(4, 8), (4, 9), (4, 7), (4, 9)];
    let matching = |index: usize| cohort_identities[index] == (4, 9);
    assert_eq!(first_generation_cohort(1, matching), None);
    assert_eq!(first_generation_cohort(4, |index| {
        assert!(index < 2, "a later cohort was inspected after a full match");
        matching(index)
    }), Some(1));
    assert_eq!(first_generation_cohort(0, |_| panic!("an empty queue was inspected")), None);
}

#[test]
fn observation_cohort_counts_all_surviving_replies() {
    use cma_conversation_service::observation_generation_rules::observation_cohort_room;
    let counts = [60, 40];
    assert!(observation_cohort_room(1, |index| counts[index], 100));
    assert!(!observation_cohort_room(2, |index| counts[index], 100));
    assert!(observation_cohort_room(2, |index| counts[index], 101));
    assert!(!observation_cohort_room(2, |index| [usize::MAX, 1][index], 100));
}

#[test]
fn observation_generation_join_refuses_full_and_keeps_the_first_exact_cohort() {
    use cma_conversation_service::observation_generation_rules::{generation_cohort_join, GenerationCohortJoin};
    assert_eq!(generation_cohort_join(1, false, |_| panic!("a full queue compared Agent records")), GenerationCohortJoin::Full);
    let cohort_identities = [(4, 8), (4, 9), (4, 7), (4, 9)];
    let matches = |index: usize| cohort_identities[index] == (4, 9);
    assert_eq!(generation_cohort_join(1, true, matches), GenerationCohortJoin::New);
    assert_eq!(generation_cohort_join(4, true, matches), GenerationCohortJoin::Existing(1));
}
