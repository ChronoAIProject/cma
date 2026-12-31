verus! {
    pub open spec fn published_response_candidate<Command>(
        origin: Option<Command>, agent: &str, result: Option<CandidateKey<'_, Command>>,
    ) -> bool {
        &&& result.is_some() == origin.is_some()
        &&& if let Some(key) = result {
            origin == Some(key.origin) && key.agent@ == agent@
        } else {
            true
        }
    }
}
