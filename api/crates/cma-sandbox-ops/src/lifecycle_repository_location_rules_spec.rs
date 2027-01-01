verus! {

pub open spec fn lifecycle_repository_location_rule(
    behavior: SetupBehavior, repository: Option<LifecycleRepository<'_>>,
    initial_message: bool, operation_id: &str, result: LifecycleRepositoryLocation<'_>,
) -> bool {
    let public = behavior is PublicRepository;
    let legacy = behavior is Legacy;
    let connected = repository.is_some() && (initial_message || repository.unwrap().operation_present);
    match result {
        LifecycleRepositoryLocation::Unavailable =>
            public && (repository.is_none() || repository.unwrap().reference.is_none()),
        LifecycleRepositoryLocation::PublicSnapshot { url, commit, operation_id: actual } =>
            public && repository.is_some() && repository.unwrap().reference.is_some()
            && url@ == repository.unwrap().url@ && commit@ == repository.unwrap().reference.unwrap()@
            && actual@ == operation_id@,
        LifecycleRepositoryLocation::ConnectedSnapshot { url, reference, connection } =>
            !public && connected && url@ == repository.unwrap().url@
            && reference == repository.unwrap().reference && connection == repository.unwrap().connection,
        LifecycleRepositoryLocation::LegacyRepository { url, reference } =>
            legacy && repository.is_some() && !connected && url@ == repository.unwrap().url@
            && reference == repository.unwrap().reference,
        LifecycleRepositoryLocation::Directory(name) =>
            !public && !connected && !(legacy && repository.is_some()) && name@ == "workspace"@,
    }
}

}
