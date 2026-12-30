use std::fs;
use std::path::Path;
use std::time::Duration;
use tokio::time::{sleep_until, Instant};

/// Wait for a test process to publish the expected contents of a marker.
pub(crate) async fn wait_for_marker<T>(
    path: &Path,
    timeout: Duration,
    mut accept: impl FnMut(&str) -> Option<T>,
) -> T {
    let deadline = Instant::now() + timeout;
    let mut last_content = None;
    loop {
        let read_error = match fs::read_to_string(path) {
            Ok(content) => {
                if let Some(value) = accept(&content) {
                    return value;
                }
                last_content = Some(content);
                None
            }
            Err(error) => Some(error),
        };
        let now = Instant::now();
        assert!(
            now < deadline,
            "timed out waiting for test marker {} (last content: {:?}, read error: {:?})",
            path.display(),
            last_content.as_deref().unwrap_or("<unread>"),
            read_error
        );
        sleep_until((now + Duration::from_millis(10)).min(deadline)).await;
    }
}

/// A newline commits the record, since a prefix of a PID can also parse.
pub(crate) fn parse_pids<const N: usize>(content: &str) -> Option<[i32; N]> {
    let record = content.strip_suffix('\n')?;
    if record.contains('\n') {
        return None;
    }
    let mut fields = record.split_ascii_whitespace();
    let mut pids = [0; N];
    for pid in &mut pids {
        *pid = fields.next()?.parse().ok().filter(|&pid| pid > 0)?;
    }
    fields.next().is_none().then_some(pids)
}

pub(crate) async fn wait_for_pids<const N: usize>(path: &Path, timeout: Duration) -> [i32; N] {
    wait_for_marker(path, timeout, parse_pids::<N>).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;
    use tokio::time::sleep;

    struct Marker(PathBuf);

    impl Marker {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("cma-test-marker-{}", uuid::Uuid::new_v4())))
        }
    }

    impl Drop for Marker {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn waits_for_the_last_digit_and_newline() {
        let marker = Marker::new();
        let writer = async {
            let mut file = fs::File::create(&marker.0).unwrap();
            sleep(Duration::from_millis(50)).await;
            file.write_all(b"123 45").unwrap();
            sleep(Duration::from_millis(50)).await;
            file.write_all(b"67\n").unwrap();
        };
        let mut observed = Vec::new();
        let reader = wait_for_marker(&marker.0, Duration::from_secs(1), |content| {
            observed.push(content.to_owned());
            parse_pids(content)
        });
        let ((), pids) = tokio::join!(writer, reader);
        assert_eq!(pids, [123, 4567]);
        assert!(observed.iter().any(String::is_empty));
        assert!(observed.iter().any(|content| content == "123 45"));
    }

    #[tokio::test(start_paused = true)]
    #[should_panic(expected = "last content: \"12\"")]
    async fn timeout_records_the_last_partial_value() {
        let marker = Marker::new();
        fs::write(&marker.0, "12").unwrap();
        wait_for_pids::<1>(&marker.0, Duration::from_millis(25)).await;
    }
}
