use super::*;

#[test]
fn native_device_login_keeps_its_exact_endpoint() {
    let mut login = DeviceLogin {
        login_id: "35db4745-8321-4d90-bdd9-1ad9374c6f2e".into(),
        verification_url: "https://auth.openai.com/codex/device".into(),
        user_code: "ABCD-1234".into(),
    };
    assert_eq!(validate_device_login(&login), Ok(()));

    for url in [
        "http://auth.openai.com/codex/device",
        "https://example.invalid/codex/device",
        "https://auth.openai.com/codex/device/other",
        "https://user@auth.openai.com/codex/device",
        "https://:password@auth.openai.com/codex/device",
        "https://auth.openai.com/codex/device?",
        "https://auth.openai.com/codex/device#",
    ] {
        login.verification_url = url.into();
        assert_eq!(
            validate_device_login(&login),
            Err(SubscriptionError::InvalidAccount)
        );
    }
    login.verification_url = "https://auth.openai.com/codex/device".into();
    login.user_code = "ABCD_1234".into();
    assert_eq!(
        validate_device_login(&login),
        Err(SubscriptionError::InvalidAccount)
    );
    login.user_code = "ABCD-1234".into();
    login.login_id = "not-a-uuid".into();
    assert_eq!(
        validate_device_login(&login),
        Err(SubscriptionError::InvalidAccount)
    );
}
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use std::{
    fs,
    io::Write as _,
    os::unix::fs::{symlink, DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("cma-cache-test-{}", uuid::Uuid::new_v4()));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[tokio::test]
async fn native_cache_reads_atomic_replacement_and_rejects_nonprivate_files() {
    let fixture = Fixture::new();
    let claims =
        json!({"exp": 1000, "https://api.openai.com/auth": {"chatgpt_account_id": "fixture"}});
    let mut document = json!({"tokens": {
        "access_token": format!("fixture.{}.fixture", URL_SAFE_NO_PAD.encode(claims.to_string())),
        "refresh_token": "synthetic-refresh", "id_token": "synthetic-id", "account_id": "fixture"
    }});
    let path = fixture.write("auth.json", &document.to_string());
    document["tokens"]["login_owner_id"] = "synthetic-login".into();
    let renewed = document.to_string();
    fs::rename(fixture.write("replacement.json", &renewed), &path).unwrap();
    assert_eq!(read_native_cache(&path).await.unwrap().expose(), renewed);

    let alias = fixture.0.join("alias.json");
    symlink(&path, &alias).unwrap();
    assert_eq!(
        read_native_cache(&alias).await.unwrap_err(),
        SubscriptionError::InvalidAccount
    );
    fs::hard_link(&path, fixture.0.join("hard-link.json")).unwrap();
    assert_eq!(
        read_native_cache(&path).await.unwrap_err(),
        SubscriptionError::InvalidAccount
    );
    fs::remove_file(fixture.0.join("hard-link.json")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        read_native_cache(&path).await.unwrap_err(),
        SubscriptionError::InvalidAccount
    );

    let mut at_limit = renewed;
    at_limit.extend(std::iter::repeat_n(' ', 131_072 - at_limit.len()));
    let at_limit_path = fixture.write("at-limit.json", &at_limit);
    assert_eq!(
        read_native_cache(&at_limit_path).await.unwrap().expose(),
        at_limit
    );
    at_limit.push(' ');
    assert_eq!(
        read_native_cache(&fixture.write("over-limit.json", &at_limit))
            .await
            .unwrap_err(),
        SubscriptionError::InvalidAccount
    );
}

#[tokio::test]
async fn native_process_keeps_and_cleans_its_private_home() {
    let fixture = Fixture::new();
    let cache = SecretValue::new("synthetic native cache".to_owned());
    let failed_home = fixture.0.join("failed");
    let failed = NativeCodex::open_with_home(
        &fixture.0.join("missing-binary"),
        Some(&cache),
        failed_home.clone(),
    )
    .await;
    assert!(matches!(failed, Err(SubscriptionError::Unavailable)));
    assert!(!failed_home.exists());

    let binary = fixture.write(
        "native-fixture",
        r#"#!/bin/sh
IFS= read -r request || exit 1
case "$request" in *'"id":1'*) ;; *) exit 2 ;; esac
printf '%s\n' '{"id":1,"result":{}}'
IFS= read -r notice || exit 1
IFS= read -r request || exit 1
case "$request" in *'"id":2'*) ;; *) exit 3 ;; esac
printf '%s\n' '{"id":1,"result":"earlier reply"}'
printf '%s\n' '{"id":2,"result":"current reply"}'
while IFS= read -r request; do :; done
"#,
    );
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    let home = fixture.0.join("active");
    let mut native = NativeCodex::open_with_home(&binary, Some(&cache), home.clone())
        .await
        .unwrap();
    let seeded = home.join("auth.json");
    assert_eq!(
        fs::metadata(&home).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(&seeded).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::read_to_string(seeded).unwrap(), cache.expose());
    assert_eq!(
        native.call("fixture/read", json!({})).await.unwrap(),
        json!("current reply")
    );

    drop(native);
    tokio::time::timeout(Duration::from_secs(2), async {
        while home.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("native process cleanup did not retire its private home");
}
