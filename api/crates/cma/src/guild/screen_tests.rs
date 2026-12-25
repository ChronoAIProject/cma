use super::*;
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

/// A body as this service's own credentials have one. Put together here
/// so that no such value stands in this file.
fn hex_body() -> String {
    "0123456789abcdef".repeat(4)
}

#[test]
fn what_is_shaped_like_one_of_this_services_own_credentials_is_taken_out() {
    let body = hex_body();
    let signing = format!("whsec_{}", "QUJD".repeat(11));
    for (text, expected) in [
        (
            format!("key nyx_{body} end"),
            "key [REDACTED] end".to_owned(),
        ),
        (format!("nyx_{body}"), "[REDACTED]".to_owned()),
        (
            format!("\"nyxid_ag_{body}\","),
            "\"[REDACTED]\",".to_owned(),
        ),
        (
            format!("TOKEN=cma_at_{body}\nnext"),
            "TOKEN=[REDACTED]\nnext".to_owned(),
        ),
        (format!("é{signing}é"), "é[REDACTED]é".to_owned()),
        // Each of two, and one right after another kind.
        (
            format!("nyx_{body} nyx_{body}"),
            "[REDACTED] [REDACTED]".to_owned(),
        ),
        (
            format!("cma_at_{body}/nyxid_ag_{body}"),
            "[REDACTED]/[REDACTED]".to_owned(),
        ),
    ] {
        assert_eq!(own_removed(&text), expected);
    }
    // Words that only begin the same way stay as they are.
    for text in [
        "nyx_service_connection_names",
        "nyx_0123456789abcde",
        "the cma_at_ prefix and whsec_ too",
        "my_nyx_0123456789abcdef0123456789abcdef",
        "",
        "plain words, 中文 and é",
    ] {
        assert_eq!(own_removed(text), text);
    }
}

/// An executable in the scanner's place.
struct Scanner(PathBuf);

impl Scanner {
    fn new(body: &str) -> Self {
        let directory =
            std::env::temp_dir().join(format!("cma-guild-screen-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("scanner");
        let version = "if [ \"$1\" = version ]; then printf '8.30.1\\n'; exit 0; fi";
        fs::write(&path, format!("#!/bin/sh\n{version}\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        Self(path)
    }

    fn screen(&self) -> GuildAnswerScreen {
        GuildAnswerScreen(GitleaksScanner::new(self.0.clone()))
    }
}

impl Drop for Scanner {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
}

#[tokio::test]
async fn text_leaves_without_this_services_own_credentials_and_what_the_scanner_finds() {
    // The scanner is shown the text with this service's own kinds taken
    // out already, and finds one of another kind.
    let scanner = Scanner::new(
        "input=$(/bin/cat)\ncase \"$input\" in *nyx_0123*) exit 7;; esac\n\
         case \"$input\" in *other-kind*) printf '[{\"Secret\":\"other-kind\"}]'; exit 42;; esac\n\
         printf '[]'",
    );
    let text = format!("one nyx_{} two other-kind three", hex_body());
    let screened = scanner.screen().screened(&text).await;
    assert_eq!(
        screened.as_deref(),
        Some("one [REDACTED] two [REDACTED] three")
    );
}

#[tokio::test]
async fn text_the_scanner_cannot_vouch_for_does_not_leave() {
    let missing = GuildAnswerScreen(GitleaksScanner::new("/nonexistent/cma-scanner".into()));
    assert_eq!(missing.screened("plain words").await, None);
    let failing = Scanner::new("/bin/cat >/dev/null\nexit 1");
    assert_eq!(failing.screen().screened("plain words").await, None);
    // Not even what holds only a credential of this service's own kind,
    // which was taken out before the scanner was asked.
    let text = format!("nyx_{}", hex_body());
    assert_eq!(failing.screen().screened(&text).await, None);
}
