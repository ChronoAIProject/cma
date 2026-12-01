use super::*;

#[tokio::test]
async fn replacement_fails_at_the_short_startup_deadline() {
    let root = TestDirectory::new();
    let mut child = serving_process(&root.0.join("held"), None, false);
    let (_stop, shutdown) = watch::channel(false);
    let (state, _) = watch::channel(State::Restarting);
    let mut recovery = Recovery {
        state,
        shutdown,
        budget: RestartBudget::new(),
        identity: watch::Sender::new(None),
        startup_limit: SHORT_STARTUP_LIMIT,
    };

    tokio::time::pause();
    let started = Instant::now();
    let (end, ready_since) = recovery.drive(&mut child, 1, None).await;
    let elapsed = started.elapsed();
    tokio::time::resume();

    child.finish(false).await.unwrap();
    assert!(matches!(end, End::StartupTimeout));
    assert_eq!(ready_since, None);
    assert!(
        (SHORT_STARTUP_LIMIT..=SHORT_STARTUP_LIMIT + Duration::from_millis(1)).contains(&elapsed)
    );
}

#[tokio::test]
async fn replacement_authenticates_after_thirty_seconds_with_extended_startup() {
    let root = TestDirectory::new();
    let release = root.0.join("release");
    let mut child = serving_process(&release, None, false);
    let (stop, shutdown) = watch::channel(false);
    let (state, mut current) = watch::channel(State::Restarting);
    let startup_limit = Duration::from_secs(90);
    let mut recovery = Recovery {
        state,
        shutdown,
        budget: RestartBudget::new(),
        identity: watch::Sender::new(None),
        startup_limit,
    };

    tokio::time::pause();
    let started = Instant::now();
    let observe = async {
        tokio::time::sleep(Duration::from_secs(45)).await;
        assert!(matches!(*current.borrow(), State::Restarting));
        // The fixture child uses the real clock to serve the authenticated display.
        tokio::time::resume();
        std::fs::write(release, b"").unwrap();
        let generation = ready_generation(&mut current).await;
        let mut display = connect(&generation, DISPLAY_URL).await.unwrap();
        assert_eq!(
            display.next().await.unwrap().unwrap(),
            Message::Binary(b"RFB 003.008\n".to_vec()),
        );
        stop.send(true).unwrap();
    };
    let ((end, ready_since), ()) = tokio::join!(recovery.drive(&mut child, 1, None), observe);
    child.finish(false).await.unwrap();
    assert!(matches!(end, End::Shutdown));
    let elapsed = ready_since.unwrap().duration_since(started);
    assert!((Duration::from_secs(45)..startup_limit).contains(&elapsed));
}

#[tokio::test]
async fn an_exited_desktop_rotates_the_token_and_a_live_replacement_is_drained_on_shutdown() {
    let root = TestDirectory::new();
    let trigger = root.0.join("exit");
    let release = root.0.join("replacement-ready");
    let first_ready = root.0.join("initial-ready");
    std::fs::write(&first_ready, b"").unwrap();
    let initial = serving_process(&first_ready, Some(&trigger), false);
    let first_token = initial.websocket_token().to_owned();
    let first_identity = initial.live_process_identity().unwrap();
    let identity = watch::Sender::new(None);
    let observed_identity = identity.clone();
    let (stop, signal) = watch::channel(false);
    let (state, mut current) = watch::channel(State::Starting);
    let launches = Arc::new(AtomicUsize::new(0));
    let count = launches.clone();
    let second_ready = release.clone();
    let task = tokio::spawn(async move {
        let mut driver = Recovery {
            state,
            shutdown: signal,
            budget: RestartBudget::new(),
            identity,
            startup_limit: SHORT_STARTUP_LIMIT,
        };
        driver
            .run(
                initial,
                move || {
                    count.fetch_add(1, Ordering::SeqCst);
                    Ok(serving_process(&second_ready, None, false))
                },
                None,
            )
            .await;
    });
    let old = ready_generation(&mut current).await;
    assert_eq!(old.token(), first_token);
    assert_eq!(*observed_identity.borrow(), Some(first_identity));
    std::fs::write(&trigger, b"").unwrap();
    tokio::time::timeout(Duration::from_secs(2), old.invalidated())
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while launches.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(tokio::time::timeout(
        Duration::from_millis(250),
        current.wait_for(|state| matches!(state, State::Ready(_) | State::Failed),)
    )
    .await
    .is_err());
    assert!(first_ready.exists());
    std::fs::write(release, b"").unwrap();
    let replacement = ready_generation(&mut current).await;
    assert_ne!(replacement.token(), first_token);
    let (pid, ticks) = observed_identity.borrow().unwrap();
    assert_ne!((pid, ticks), first_identity);
    assert_eq!(
        crate::desktop_process::guardian::leader_start_ticks(pid),
        Some(ticks)
    );
    assert_eq!(launches.load(Ordering::SeqCst), 1);
    assert!(replacement.active());
    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(3), task)
        .await
        .unwrap()
        .unwrap();
    assert!(!replacement.active());
    assert_eq!(*observed_identity.borrow(), None);
    assert_eq!(launches.load(Ordering::SeqCst), 1);
}
