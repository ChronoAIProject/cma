verus! {

pub open spec fn checkpoint_schema_rule(version: i64, known: bool) -> bool {
    known == (version == 1)
}

pub open spec fn checkpoint_publication_confirmed_rule(
    sandbox_matches: bool, checkpoint_matches: Option<bool>, confirmed: bool,
) -> bool {
    confirmed == (sandbox_matches && checkpoint_matches == Some(true))
}

}
