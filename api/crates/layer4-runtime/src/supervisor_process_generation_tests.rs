use super::*;

#[tokio::test]
async fn lower_runtime_generation_cannot_mutate_after_home_authority_advances() {
    let fixture = Fixture::new();
    let supervisor = fixture.start().await;
    bootstrap_home(&supervisor, Vec::new()).await;

    let mut successor = fixture.config.clone();
    successor.generation += 1;
    crate::persistent_home::initialize(&successor).unwrap();
    crate::persistent_home::verify(&successor).unwrap();

    for refused in [
        initialize(&supervisor, 2).await,
        rotate(&supervisor, 2).await,
    ] {
        assert_ne!(refused.0, axum::http::StatusCode::OK);
        assert_eq!(refused.1["code"], "persistent_home_invalid");
    }
    assert!(!fixture.config.home.join("project").exists());
    assert!(Supervisor::new(fixture.config.clone(), SupervisorBoundary::default()).is_err());
}
