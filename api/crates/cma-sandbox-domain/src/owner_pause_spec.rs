verus! {

pub closed spec fn credit_pause_episode_facts(episode: &CreditPauseEpisode<'_>)
    -> (Seq<char>, Seq<char>, u64)
{
    (episode.person@, episode.service@, episode.restricted_since_revision)
}

pub open spec fn credit_pause_cause_rule(
    person: &str,
    service: &str,
    standing_revision: u64,
    episode: Option<u64>,
    result: Option<OwnerPauseCause<'_>>,
) -> bool {
    let admitted = episode.is_some() && 0 < episode.unwrap() <= standing_revision;
    match result {
        Some(OwnerPauseCause::CreditStop(cause)) => {
            admitted && credit_pause_episode_facts(&cause) == (person@, service@, episode.unwrap())
        },
        None => !admitted,
    }
}

pub open spec fn credit_pause_key_rule(
    episode: &CreditPauseEpisode<'_>,
    result: (&str, &str, u64),
) -> bool {
    credit_pause_episode_facts(episode) == (result.0@, result.1@, result.2)
}

}
