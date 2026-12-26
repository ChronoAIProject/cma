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

/// A line that holds `shaped` and nothing else to take out, as it leaves.
fn without(shaped: &str) -> String {
    own_removed(&format!("it is {shaped}, as asked"))
}

const GONE: &str = "it is [REDACTED], as asked";

#[test]
fn an_agents_access_to_this_services_tools_is_taken_out() {
    // Issued as 64 hexadecimal digits.
    assert_eq!(without(&format!("cma_at_{}", hex_body())), GONE);
}

#[test]
fn an_agents_access_to_a_channels_tools_is_taken_out() {
    // Accepted where the Agent runs as 64 hexadecimal digits.
    assert_eq!(without(&format!("cma_ct_{}", hex_body())), GONE);
}

#[test]
fn an_agents_access_to_a_relayed_tool_is_taken_out_whole() {
    // Issued as an id and its signature, 64 hexadecimal digits each.
    // Neither is left behind.
    let signed = "fedcba9876543210".repeat(4);
    assert_eq!(without(&format!("cma_pt_{}_{signed}", hex_body())), GONE);
}

#[test]
fn what_the_identity_source_issues_unmarked_is_taken_out() {
    // 64 hexadecimal digits, and 32 as it once wrote them.
    assert_eq!(without(&format!("nyx_{}", hex_body())), GONE);
    assert_eq!(without(&format!("nyxid_{}", &hex_body()[..32])), GONE);
}

#[test]
fn every_marked_kind_of_the_identity_source_is_taken_out() {
    // Each is issued as its mark and hexadecimal digits.
    for mark in [
        "clk",
        "clk_custom",
        "bcl",
        "bwh",
        "cwh",
        "owk",
        "owi",
        "obt",
        "trg",
        "twh",
        "sso_ui",
        "nauth",
        "nreg",
        "pli",
        "akl",
        "diag",
    ] {
        let shaped = format!("nyx_{mark}_{}", hex_body());
        assert_eq!(without(&shaped), GONE, "{mark}");
    }
    assert_eq!(without(&format!("nyxid_ag_{}", hex_body())), GONE);
}

#[test]
fn a_sign_in_code_of_the_identity_source_is_taken_out() {
    // Issued as 32 bytes in URL-safe encoding: letters of both cases,
    // digits, `-` and `_`.
    let body = format!("{}Q7k", "Ab3-_xYz".repeat(5));
    assert_eq!(body.len(), 43);
    for mark in ["adc", "adc2"] {
        let shaped = format!("nyx_{mark}_{body}");
        assert_eq!(without(&shaped), GONE, "{mark}");
    }
}

#[test]
fn what_the_identity_source_names_its_tools_and_fields_stays() {
    for text in [
        "nyx__call_tool",
        "nyx__list_connected_services",
        "nyxid__set_agent_operations",
        "nyxid_service_outcome",
        "nyxid_attachment_url",
        "nyx_session and nyx_service_connection_names",
        "cma_ct_ and cma_pt_ begin two kinds",
        "cma_pt_0123_abcd",
    ] {
        assert_eq!(own_removed(text), text);
    }
}

/// An executable in the scanner's place.
pub(crate) struct Scanner(PathBuf);

impl Scanner {
    pub(crate) fn new(body: &str) -> Self {
        let directory =
            std::env::temp_dir().join(format!("cma-guild-screen-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("scanner");
        let version = "if [ \"$1\" = version ]; then printf '8.30.1\\n'; exit 0; fi";
        fs::write(&path, format!("#!/bin/sh\n{version}\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        Self(path)
    }

    pub(crate) fn screen(&self) -> GuildAnswerScreen {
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
