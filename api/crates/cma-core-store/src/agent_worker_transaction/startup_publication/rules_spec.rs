verus! {

pub open spec fn ready_asked_rule(proved: bool, at: Option<u64>, asked: bool) -> bool {
    asked <==> proved && at is Some
}

pub open spec fn ready_commit_rule(ended: Option<ReadyAnswer>, commits: bool) -> bool {
    commits <==> ended == Some(ReadyAnswer::Committed)
}

pub open spec fn ready_reread_rule<T, E>(read: Result<T, E>, unresolved: T, answer: T) -> bool {
    match read {
        Ok(found) => answer == found,
        Err(_) => answer == unresolved,
    }
}

}
