use super::*;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::os::fd::{FromRawFd, OwnedFd};

fn pipe_pair() -> (std::fs::File, std::fs::File) {
    let mut fds = [0_i32; 2];
    assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
    // SAFETY: libc::pipe initialized both file descriptors cleanly.
    let read = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fds[0]) });
    let write = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fds[1]) });
    (read, write)
}

fn unused_loopback_port() -> u16 {
    let probe = TcpListener::bind("127.0.0.1:0").unwrap();
    probe.local_addr().unwrap().port()
}

fn os_args(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

#[test]
fn parse_port_accepts_positional_flag_and_rejects_invalid() {
    assert_eq!(parse_port(&os_args(&["9090"])), Ok(9090));
    assert_eq!(parse_port(&os_args(&["9091"])), Ok(9091));
    assert_eq!(parse_port(&os_args(&["--port", "9092"])), Ok(9092));
    assert_eq!(parse_port(&os_args(&["0"])), Err(()));
    assert_eq!(parse_port(&os_args(&["--port", "0"])), Err(()));
    assert_eq!(parse_port(&os_args(&["--port", "not-a-port"])), Err(()));
    assert_eq!(parse_port(&os_args(&["--unknown", "9090"])), Err(()));
    assert_eq!(parse_port(&os_args(&["9090", "extra"])), Err(()));
}

#[test]
fn relay_retries_connect_writes_marker_and_relays_clean_eof() {
    let port = unused_loopback_port();
    let (stdin_read, mut stdin_write) = pipe_pair();
    let (mut stdout_read, stdout_write) = pipe_pair();

    let relay_thread = std::thread::spawn(move || {
        relay_fds(
            stdin_read.as_raw_fd(),
            stdout_write.as_raw_fd(),
            port,
            Duration::from_secs(3),
        )
    });

    // Let the relay hit initial ConnectionRefused before binding.
    std::thread::sleep(Duration::from_millis(60));
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let (mut peer, _) = listener.accept().unwrap();

    let mut marker = [0_u8; 11];
    stdout_read.read_exact(&mut marker).unwrap();
    assert_eq!(&marker, b"CMA-EXEC-1\n");

    stdin_write.write_all(b"ping").unwrap();
    let mut received = [0_u8; 4];
    peer.read_exact(&mut received).unwrap();
    assert_eq!(&received, b"ping");

    peer.write_all(b"pong").unwrap();
    peer.shutdown(std::net::Shutdown::Write).unwrap();
    drop(peer);

    let mut reply = Vec::new();
    stdout_read.read_to_end(&mut reply).unwrap();
    assert_eq!(reply, b"pong");

    // Relay exits cleanly on peer EOF even before stdin is dropped.
    relay_thread.join().unwrap().unwrap();
    drop(stdin_write);
}

#[test]
fn relay_errors_without_marker_when_retry_deadline_expires() {
    let port = unused_loopback_port();
    let (stdin_read, _stdin_write) = pipe_pair();
    let (mut stdout_read, stdout_write) = pipe_pair();

    let result = relay_fds(
        stdin_read.as_raw_fd(),
        stdout_write.as_raw_fd(),
        port,
        Duration::from_millis(120),
    );
    drop(stdout_write);
    assert!(result.is_err());

    let mut out = Vec::new();
    stdout_read.read_to_end(&mut out).unwrap();
    assert!(out.is_empty());
}

#[test]
fn relay_stops_retrying_promptly_when_caller_closes_stdin() {
    let port = unused_loopback_port();
    let (stdin_read, stdin_write) = pipe_pair();
    let (_stdout_read, stdout_write) = pipe_pair();

    let started = Instant::now();
    let relay_thread = std::thread::spawn(move || {
        relay_fds(
            stdin_read.as_raw_fd(),
            stdout_write.as_raw_fd(),
            port,
            Duration::from_secs(5),
        )
    });

    std::thread::sleep(Duration::from_millis(40));
    drop(stdin_write);
    assert!(relay_thread.join().unwrap().is_err());
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn relay_exits_cleanly_when_caller_closes_stdin_mid_stream() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (stdin_read, stdin_write) = pipe_pair();
    let (mut stdout_read, stdout_write) = pipe_pair();

    let relay_thread = std::thread::spawn(move || {
        relay_fds(
            stdin_read.as_raw_fd(),
            stdout_write.as_raw_fd(),
            port,
            Duration::from_secs(3),
        )
    });
    let (_peer, _) = listener.accept().unwrap();
    let mut marker = [0_u8; 11];
    stdout_read.read_exact(&mut marker).unwrap();
    assert_eq!(&marker, b"CMA-EXEC-1\n");

    let started = Instant::now();
    drop(stdin_write);
    relay_thread.join().unwrap().unwrap();
    assert!(started.elapsed() < Duration::from_secs(1));
}
