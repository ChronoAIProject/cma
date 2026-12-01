use super::*;

#[tokio::test]
async fn open_notice_requires_the_current_owner_and_exact_open_fence() {
    let fixture = Fixture::new().await;
    fixture.bootstrap().await;
    let initialize = fixture.envelope(
        1,
        1,
        false,
        json!({"rt_op_id": id(11), "workspace": workspace(), "setup": commands()}),
    );
    let initialized: InitializeWorkspaceResponse = fixture
        .receipt(INITIALIZE_WORKSPACE_PATH, &initialize, None)
        .await;
    let confirmed = owner(1);
    fixture.confirm(&confirmed).await;

    let release = fixture.root.join("allow-ready");
    let launch = json!({"program": "/bin/sh", "args": ["-c", r#"
while IFS= read -r request; do
    case "$request" in
        *'"method":"initialize"'*)
            printf '%s\n' '{"jsonrpc":"2.0","id":"cma-runtime-initialize","result":{"protocolVersion":1}}'
            ;;
        *'"method":"session/new"'*)
            printf '%s\n' '{"jsonrpc":"2.0","id":"browser-challenge","method":"elicitation/create","params":{"url":"https://login.example.test/device","userCode":"fixture-code"}}'
            IFS= read -r reply
            case "$reply" in *'"action":"accept"'*) ;; *) exit 13 ;; esac
            while test ! -f "$1"; do sleep 0.05; done
            printf '%s\n' '{"jsonrpc":"2.0","id":"cma-runtime-session","result":{"sessionId":"signed-in"}}'
            ;;
    esac
done
"#, "open-notice-fixture", release.to_str().unwrap()]});
    let op_key = id(12);
    let opening = fixture.envelope(
        2,
        2,
        true,
        json!({
            "rt_op_id": op_key,
            "resources": {
                "agent_id": SLOT, "worktree": {"workspace": "project", "name": SLOT},
                "base": initialized.receipt.workspace.resolved_commit
            },
            "launch": launch
        }),
    );
    let read = |fence, operation: &str| {
        fixture.envelope(fence, 2, true, json!({"slot": SLOT, "rt_op_id": operation}))
    };
    let drive = async {
        fixture
            .receipt::<OpenAgentCompleteResponse>(
                OPEN_AGENT_COMPLETE_PATH,
                &opening,
                Some(&confirmed),
            )
            .await
    };
    let observe = async {
        let exact = read(2, &op_key);
        loop {
            let receipt: ReadOpenAgentNoticeResponse = fixture
                .receipt(OPEN_AGENT_NOTICE_PATH, &exact, Some(&confirmed))
                .await;
            if let Some(notice) = receipt.receipt.notice {
                assert_eq!(notice.url, "https://login.example.test/device");
                assert_eq!(notice.code.as_deref(), Some("fixture-code"));
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        for unauthorized in [None, Some(&owner(2))] {
            let response = fixture
                .post(OPEN_AGENT_NOTICE_PATH, &exact, unauthorized)
                .await;
            assert!(!response.status().is_success());
        }
        let wrong_key: ReadOpenAgentNoticeResponse = fixture
            .receipt(OPEN_AGENT_NOTICE_PATH, &read(2, &id(13)), Some(&confirmed))
            .await;
        assert!(wrong_key.receipt.notice.is_none());
        let stale = fixture
            .post(OPEN_AGENT_NOTICE_PATH, &read(1, &op_key), Some(&confirmed))
            .await;
        assert_eq!(stale.status(), StatusCode::CONFLICT);
        std::fs::write(&release, []).unwrap();
    };
    let (ready, ()) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(drive, observe)
    })
    .await
    .expect("the current owner can read the challenge before Open completes");
    assert_eq!(ready.receipt.rt_op_id, op_key);
    let after: ReadOpenAgentNoticeResponse = fixture
        .receipt(OPEN_AGENT_NOTICE_PATH, &read(2, &op_key), Some(&confirmed))
        .await;
    assert!(after.receipt.notice.is_none());
}
