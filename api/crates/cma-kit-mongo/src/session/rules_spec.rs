verus! {
    pub open spec fn barrier_database_rule(name: &str, allowed: bool) -> bool {
        allowed <==> !(set!["admin"@, "local"@, "config"@].contains(name@))
    }
}
