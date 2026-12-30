verus! {

pub open spec fn binding_page_limit_rule(limit: u16, result: Result<i64, &'static str>) -> bool {
    let positive_bounded = 1 <= limit <= 200;
    match result {
        Ok(page) => positive_bounded && page as int == limit as int,
        Err(reason) => !positive_bounded && reason@ == "binding page limit must be between 1 and 200"@,
    }
}

pub open spec fn binding_fence_match_rule(matched: u64, result: bool) -> bool {
    !result == (matched == 0 || matched > 1)
}

pub open spec fn recovery_observation_rule(matches_prior: Option<bool>, result: RecoveryObservation) -> bool {
    (result is Capture) == (matches_prior is None)
        && (result is Keep) == (matches_prior == Some(true))
        && (result is Refuse) == (matches_prior == Some(false))
}

impl BindingSafety {
    pub closed spec fn flags(self) -> (bool, bool, bool) {
        (self.keys, self.associations, self.preparations)
    }
}

pub open spec fn binding_index_observation_rule(previous: (bool, bool, bool), name: Option<&str>, result: (bool, bool, bool)) -> bool {
    let observed = match name {
        Some(value) => Some(value@),
        None => None,
    };
    (!result.0 == (!previous.0 && observed != Some("record.key_sha256_1"@)))
        && (!result.1 == (!previous.1 && observed != Some("binding_generation_agent"@)))
        && (!result.2 == (!previous.2 && observed != Some("binding_id_1_generation_1"@)))
}

}
