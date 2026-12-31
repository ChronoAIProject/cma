use cma_sandbox_domain::owner_pause::{credit_pause_cause, OwnerPauseCause};
use vstd::prelude::*;

verus! {

fn check_credit_pause_cause() {
    let missing = credit_pause_cause("person", "service", 1, None);
    let zero = credit_pause_cause("person", "service", 1, Some(0));
    let later = credit_pause_cause("person", "service", 1, Some(2));
    let exact = credit_pause_cause("person", "service", 1, Some(1));
    let same_episode = credit_pause_cause("person", "service", 9, Some(1));
    assert(missing.is_none() && zero.is_none() && later.is_none() && exact.is_some() && same_episode.is_some());
    let OwnerPauseCause::CreditStop(first) = exact.unwrap();
    let OwnerPauseCause::CreditStop(later) = same_episode.unwrap();
    let first = first.key();
    let later = later.key();
    assert(first.2 == 1 && later.2 == 1); // checks credit_pause_cause_rule with owner_pause_client::check_credit_pause_cause in credit_pause_cause_keeps_the_exact_episode
}

fn check_credit_pause_key() {
    let cause = credit_pause_cause("a", "b", 9, Some(5));
    let OwnerPauseCause::CreditStop(episode) = cause.unwrap();
    let key = episode.key();
    assert(key.0@ == "a"@ && key.1@ == "b"@ && key.2 == 5); // checks credit_pause_key_rule with owner_pause_client::check_credit_pause_key in credit_pause_cause_keeps_the_exact_episode
}

}
