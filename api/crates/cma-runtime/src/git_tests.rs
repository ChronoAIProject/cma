use super::*;
use crate::test_markers::{parse_pids, wait_for_pids};
use std::path::{Path, PathBuf};

#[test]
fn inherited_git_environment_is_removed() {
    assert!(!retain_inherited_environment("GIT_DIR"));
    assert!(!retain_inherited_environment("GIT_CONFIG_COUNT"));
    assert!(retain_inherited_environment("PATH"));
    assert!(retain_inherited_environment("HTTPS_PROXY"));
}

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("cma-git-budget-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    async fn wait_started(&self) {
        wait_for_pids::<1>(&self.0.join("started"), Duration::from_secs(10)).await;
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn runtime_git_waits_for_maintenance_in_both_source_modes() {
    let fixture = Fixture::new();
    for allow_local in [false, true] {
        let config = GitRunner::new(allow_local)
            .checked(
                &fixture.0,
                ["config", "--list"],
                "inspect runtime Git configuration",
            )
            .await
            .unwrap()
            .stdout;
        let entries: Vec<_> = config.split_whitespace().collect();
        for setting in ["gc.autodetach=false", "maintenance.autodetach=false"] {
            assert!(
                entries.contains(&setting),
                "runtime Git must finish maintenance before setup: {setting}"
            );
        }
        assert_eq!(entries.contains(&"protocol.file.allow=always"), allow_local);
    }
}

struct RunningGit<T> {
    task: tokio::task::JoinHandle<Result<T>>,
    process_group_file: PathBuf,
}

impl<T> Drop for RunningGit<T> {
    fn drop(&mut self) {
        if !self.task.is_finished() {
            // A failed assertion or outer test timeout must not detach the real
            // shell alias. It runs in the GitRunner's separate process group.
            if let Some(group) = std::fs::read_to_string(&self.process_group_file)
                .ok()
                .and_then(|value| parse_pids(&value))
                .map(|[group]| group)
                .filter(|group| *group > 1)
            {
                #[cfg(unix)]
                unsafe {
                    if group != libc::getpgrp() {
                        libc::kill(-group, libc::SIGKILL);
                    }
                }
            }
            self.task.abort();
        }
    }
}

fn start(path: &Path, operation: &'static str) -> RunningGit<GitOutput> {
    let path = path.to_owned();
    let process_group_file = path.join("started");
    let task = tokio::spawn(async move {
        // A real Git subprocess with controlled progress, without changing PATH
        // or process-global configuration shared by concurrent runtime tests.
        let args = [
            "-c",
            "alias.cma-budget=!ps -o pgid= -p $$ > started; while ! test -f release; do sleep 0.01; done; printf complete",
            "cma-budget",
        ];
        let runner = GitRunner::new(false);
        match operation {
            "clone workspace" => runner.checked_clone(&path, args).await,
            "add worktree" => runner.checked_checkout(&path, args, operation).await,
            _ => runner.checked(&path, args, operation).await,
        }
    });
    RunningGit {
        task,
        process_group_file,
    }
}

#[tokio::test]
async fn checkouts_can_finish_after_the_ordinary_git_deadline() {
    for operation in ["clone workspace", "add worktree"] {
        let fixture = Fixture::new();
        let mut running = start(&fixture.0, operation);
        fixture.wait_started().await;
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(121)).await;
        tokio::task::yield_now().await;
        assert!(
            !running.task.is_finished(),
            "{operation} retained the ordinary 120s deadline"
        );
        std::fs::write(fixture.0.join("release"), b"").unwrap();
        tokio::time::resume();
        let output = tokio::time::timeout(Duration::from_secs(10), &mut running.task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(output.stdout, "complete");
    }
}

#[tokio::test]
async fn ordinary_git_operations_keep_the_shorter_deadline() {
    let fixture = Fixture::new();
    let mut running = start(&fixture.0, "test operation");
    fixture.wait_started().await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(121)).await;
    tokio::task::yield_now().await;
    tokio::time::resume();
    let error = tokio::time::timeout(Duration::from_secs(10), &mut running.task)
        .await
        .unwrap()
        .unwrap()
        .err()
        .expect("ordinary Git operation exceeded its budget without failing");
    assert_eq!(error.code, "git_timeout");
    assert!(error.detail.contains("120 seconds"));
}

#[tokio::test]
async fn checkouts_still_have_a_finite_deadline_and_terminate_the_process() {
    for operation in ["clone workspace", "add worktree"] {
        let fixture = Fixture::new();
        let mut running = start(&fixture.0, operation);
        fixture.wait_started().await;
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(601)).await;
        tokio::task::yield_now().await;
        tokio::time::resume();
        let error = tokio::time::timeout(Duration::from_secs(10), &mut running.task)
            .await
            .unwrap()
            .unwrap()
            .err()
            .expect("checkout exceeded its bounded budget without failing");
        assert_eq!(error.code, "git_timeout");
        assert!(error.detail.contains("600 seconds"));
        assert!(error.detail.contains(operation));
    }
}

#[tokio::test]
async fn actual_worktree_checkout_can_finish_after_two_minutes() {
    use cma_runtime_wire::workspace::{WorkspaceRequest, WorkspaceSource, WorktreeRequest};

    let fixture = Fixture::new();
    crate::workspace_source::prepare(
        &fixture.0,
        true,
        &WorkspaceRequest::new(
            "workspace:wks_checkout_budget:prepare:v1",
            "wks_checkout_budget",
            "project",
            WorkspaceSource::Init,
        ),
    )
    .await
    .unwrap();
    let repository = fixture.0.join("project");
    let git = GitRunner::new(true);
    std::fs::write(
        repository.join(".gitattributes"),
        "checkout.txt filter=cma-budget\n",
    )
    .unwrap();
    std::fs::write(repository.join("checkout.txt"), "complete checkout\n").unwrap();
    git.checked(
        &repository,
        ["add", ".gitattributes", "checkout.txt"],
        "stage fixture",
    )
    .await
    .unwrap();
    git.checked(
        &repository,
        [
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-m",
            "checkout fixture",
        ],
        "commit fixture",
    )
    .await
    .unwrap();
    let base = git
        .checked(&repository, ["rev-parse", "HEAD"], "read fixture commit")
        .await
        .unwrap()
        .stdout;
    let quote = |path: &Path| format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"));
    let smudge = format!(
        "ps -o pgid= -p $$ > {}; while ! test -f {}; do sleep 0.01; done; cat",
        quote(&fixture.0.join("started")),
        quote(&fixture.0.join("release")),
    );
    git.checked(
        &repository,
        ["config", "filter.cma-budget.smudge", &smudge],
        "delay fixture checkout",
    )
    .await
    .unwrap();
    let home = fixture.0.clone();
    let expected_base = base.clone();
    let mut running = RunningGit {
        task: tokio::spawn(async move {
            crate::worktree::add(
                &home,
                true,
                &WorktreeRequest::new(
                    "worktree:project:agent-slow:add:v1",
                    "project",
                    "agent-slow",
                    base,
                ),
            )
            .await
        }),
        process_group_file: fixture.0.join("started"),
    };
    fixture.wait_started().await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(121)).await;
    tokio::task::yield_now().await;
    assert!(
        !running.task.is_finished(),
        "actual worktree addition kept the ordinary Git deadline"
    );
    std::fs::write(fixture.0.join("release"), b"").unwrap();
    tokio::time::resume();
    let receipt = tokio::time::timeout(Duration::from_secs(10), &mut running.task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(receipt.base_commit, expected_base);
    assert_eq!(receipt.branch, "cma/agent-slow");
    assert_eq!(
        std::fs::read_to_string(Path::new(&receipt.path).join("checkout.txt")).unwrap(),
        "complete checkout\n"
    );
}

#[tokio::test]
async fn pipe_output_drains_past_the_cap_and_reports_failure() {
    async fn drain() -> (Vec<u8>, usize) {
        let (mut writer, reader) = tokio::io::duplex(1024);
        let writing = tokio::spawn(async move {
            use tokio::io::AsyncWriteExt as _;
            let bytes = vec![b'x'; 65536 + 8192];
            writer.write_all(&bytes).await.unwrap();
            bytes.len()
        });
        let output = read_bounded(reader).await.unwrap();
        (output, writing.await.unwrap())
    }

    let (output, written) = tokio::time::timeout(Duration::from_secs(5), drain())
        .await
        .unwrap();
    assert_eq!(output, vec![b'x'; 65536]);
    assert!(written > output.len());

    let fixture = Fixture::new();
    let error = GitRunner::new(false)
        .checked(
            &fixture.0,
            [
                "-c",
                "alias.cma-fixture=!printf 'bad\\177ref\\n' >&2; exit 1",
                "cma-fixture",
            ],
            "fixture failure",
        )
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "git_failed");
    assert_eq!(error.detail, "git fixture failure failed: bad ref");
}

#[test]
fn retained_git_reference_checks_the_last_inspected_record_and_held_file() {
    use flate2::{write::ZlibEncoder, Compression};
    use std::io::Write as _;
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new();
    let git_dir = fixture.0.join(".git");
    let heads = git_dir.join("refs/heads");
    let objects = git_dir.join("objects/aa");
    std::fs::create_dir_all(&heads).unwrap();
    std::fs::create_dir_all(&objects).unwrap();
    let oid = "a".repeat(40);
    let object = objects.join(&oid[2..]);
    let mut compressed =
        ZlibEncoder::new(std::fs::File::create(object).unwrap(), Compression::fast());
    compressed.write_all(b"commit 0\0").unwrap();
    compressed.finish().unwrap();

    std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/one\n").unwrap();
    std::fs::write(heads.join("one"), "ref: refs/heads/two\n").unwrap();
    std::fs::write(heads.join("two"), "ref: refs/heads/three\n").unwrap();
    std::fs::write(heads.join("three"), format!("{oid}\n")).unwrap();
    assert_eq!(resolve_loose_commit(&fixture.0, "HEAD"), Some(oid.clone()));
    std::fs::write(heads.join("three"), "ref: refs/heads/four\n").unwrap();
    std::fs::write(heads.join("four"), format!("{oid}\n")).unwrap();
    assert_eq!(resolve_loose_commit(&fixture.0, "HEAD"), None);
    assert_eq!(
        resolve_loose_commit(&fixture.0, "refs/heads/one"),
        Some(oid.clone())
    );

    std::fs::write(heads.join("edge"), format!("{oid:256}")).unwrap();
    assert_eq!(
        resolve_loose_commit(&fixture.0, "refs/heads/edge"),
        Some(oid.clone())
    );
    std::fs::write(heads.join("edge"), format!("{oid:257}")).unwrap();
    assert_eq!(resolve_loose_commit(&fixture.0, "refs/heads/edge"), None);
    symlink(heads.join("four"), heads.join("linked")).unwrap();
    assert_eq!(resolve_loose_commit(&fixture.0, "refs/heads/linked"), None);
    assert_eq!(
        resolve_loose_commit(&fixture.0, "refs/heads/../heads/four"),
        None
    );
}
