//! Taking out of a text what the scanner finds in it, against an
//! executable in the scanner's place.
use super::*;

/// A scanner that finds `needle` in what it is given and names `named`
/// within `matched` for it. It counts its scans, and refuses to be asked
/// to hide what it finds.
fn finding(needle: &str, named: &str, matched: &str) -> String {
    let found = format!(r#"[{{"Secret":"{named}","Match":"{matched}"}}]"#);
    [
        "echo scan >> \"$0.scans\"",
        "case \" $* \" in *\" --redact\"*) exit 9;; esac",
        "input=$(/bin/cat)",
        &format!("case \"$input\" in *'{needle}'*) printf '%s' '{found}'; exit 42;; esac"),
        "printf '[]'",
    ]
    .join("\n")
}

fn scans(executable: &Executable) -> usize {
    let counted = fs::read_to_string(format!("{}.scans", executable.0.display()));
    counted.map_or(0, |counted| counted.lines().count())
}

#[tokio::test]
async fn what_is_found_is_replaced_wherever_it_stands_and_the_rest_is_scanned_again() {
    let body = finding("hidden-value", "hidden-value", "key = hidden-value");
    let executable = Executable::new(&body);
    let text = "first hidden-value\nthen hidden-value again\r\nand nothing here";
    let clean = executable.scanner().redacted(text).await;
    let expected = "first [REDACTED]\nthen [REDACTED] again\r\nand nothing here";
    assert_eq!(clean.as_deref(), Some(expected));
    // Once to find it, and once to know that nothing is left.
    assert_eq!(scans(&executable), 2);

    // Text with nothing in it leaves as it is, after one scan.
    let executable = Executable::new(&body);
    let clean = executable.scanner().redacted("nothing here").await;
    assert_eq!(clean.as_deref(), Some("nothing here"));
    assert_eq!(scans(&executable), 1);
    assert_eq!(executable.scanner().redacted("").await.as_deref(), Some(""));
}

#[tokio::test]
async fn the_match_is_replaced_when_the_secret_is_not_in_the_text_as_named() {
    let body = finding("hidden-value", "named-otherwise", "key = hidden-value");
    let executable = Executable::new(&body);
    let clean = executable
        .scanner()
        .redacted("so key = hidden-value it is")
        .await;
    assert_eq!(clean.as_deref(), Some("so [REDACTED] it is"));
}

#[tokio::test]
async fn text_the_scanner_goes_on_finding_something_in_does_not_leave() {
    // What it names is nowhere in the text, so nothing can be taken out.
    let body = finding("hidden-value", "named-otherwise", "nor this");
    let executable = Executable::new(&body);
    assert_eq!(executable.scanner().redacted("a hidden-value").await, None);
    assert_eq!(scans(&executable), 4);
    // It names nothing at all.
    let executable = Executable::new("/bin/cat >/dev/null\nprintf '[{}]'\nexit 42");
    assert_eq!(executable.scanner().redacted("a hidden-value").await, None);
}

#[tokio::test]
async fn a_scanner_that_cannot_be_relied_on_lets_nothing_through() {
    let missing = GitleaksScanner::new(PathBuf::from("/nonexistent/cma-secret-scanner"));
    assert_eq!(missing.redacted("plain words").await, None);
    let unreliable = [
        "/bin/cat >/dev/null; printf '{}'; exit 0",
        "/bin/cat >/dev/null; printf '[]'; exit 42",
        "/bin/cat >/dev/null; printf '[]'; exit 7",
        "/bin/cat >/dev/null; printf '[{\"Secret\":\"words\"}]'; exit 0",
        "/bin/cat >/dev/null; printf 'not a report'; exit 42",
        "/bin/cat >/dev/null; exit 0",
    ];
    for (case, body) in unreliable.into_iter().enumerate() {
        let executable = Executable::new(body);
        assert_eq!(
            executable.scanner().redacted("plain words").await,
            None,
            "{case}"
        );
    }
    let executable = Executable::new("exit 0");
    fs::write(&executable.0, "#!/bin/sh\nprintf '8.30.0\\n'\n").unwrap();
    assert_eq!(executable.scanner().redacted("plain words").await, None);

    let slow = Executable::new("/bin/cat >/dev/null\nexec /bin/sleep 30");
    let mut scanner = slow.scanner();
    scanner.timeout = Duration::from_millis(50);
    assert_eq!(scanner.redacted("plain words").await, None);

    // Longer than the scanner takes: not scanned, and not let through.
    let executable = Executable::new(&finding("hidden-value", "hidden-value", "hidden-value"));
    let long = "a".repeat(MAX_INPUT_BYTES + 1);
    assert_eq!(executable.scanner().redacted(&long).await, None);
    assert_eq!(scans(&executable), 0);
}

#[tokio::test]
async fn the_scanner_hides_what_it_finds_only_where_the_values_are_not_needed() {
    // Asked which variable holds a credential, it is told to name no
    // value. Asked to take values out of a text, it has to name them.
    let hiding = "case \" $* \" in *\" --redact=100 \"*) ;; *) exit 9;; esac";
    let executable = Executable::new(&format!("{hiding}\n/bin/cat >/dev/null\nprintf '[]'"));
    let scanned = executable
        .scanner()
        .scan(&[variable("MODE", "development")])
        .await;
    assert_eq!(scanned, Ok(()));
    assert_eq!(executable.scanner().redacted("plain words").await, None);

    let bare = "test -z \"$HOME\" || exit 7\ncase \" $* \" in *\" --redact\"*) exit 9;; esac";
    let executable = Executable::new(&format!("{bare}\n/bin/cat >/dev/null\nprintf '[]'"));
    let clean = executable.scanner().redacted("plain words").await;
    assert_eq!(clean.as_deref(), Some("plain words"));
}

#[tokio::test]
#[ignore = "requires checksum-verified gitleaks 8.30.1 at CMA_TEST_GITLEAKS"]
async fn pinned_engine_takes_what_it_finds_out_of_long_and_many_lined_text() {
    let scanner = pinned();
    let alphabet = "aB3dE6gH9jK2mN5pQ8sT1vW4yZ7cF0iL";
    let body: String = alphabet.chars().cycle().take(36).collect();
    let planted = format!("npm_{body}");
    let plain = "The build passes.\nNothing to report.";
    assert_eq!(scanner.redacted(plain).await.as_deref(), Some(plain));

    // On a line of its own, twice, between other lines, and after a line
    // ending of the other kind.
    let text = format!("Summary\r\ntoken: {planted}\nmore\n\nagain {planted} here\n");
    let clean = scanner.redacted(&text).await.unwrap();
    assert!(!clean.contains(&body) && clean.matches(REDACTED).count() == 2);
    assert!(clean.starts_with("Summary\r\n") && clean.ends_with(" here\n"));

    // At the end of one line far longer than the scanner's columns are
    // right for, and deep in a text of many lines.
    let long = format!("{} {planted}", "word ".repeat(60_000));
    let clean = scanner.redacted(&long).await.unwrap();
    assert!(!clean.contains(&body) && clean.ends_with(REDACTED));
    let deep = format!(
        "{}key {planted}\n{}",
        "line\n".repeat(40_000),
        "line\n".repeat(40_000)
    );
    let clean = scanner.redacted(&deep).await.unwrap();
    assert!(!clean.contains(&body) && clean.matches(REDACTED).count() == 1);
    assert_eq!(clean.lines().count(), 80_001);
}
