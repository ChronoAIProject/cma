//! Fixed bounded synchronous stdio-to-loopback relay with zero Tokio startup.
//! Matches `runtime_control_relay.py` framing (`CMA-EXEC-1\n`), retry/EOF, and
//! silent exit-70 error semantics.

use std::ffi::OsString;
use std::io;
use std::net::{SocketAddr, TcpStream};
use std::os::fd::{AsRawFd, RawFd};
use std::time::{Duration, Instant};

const DEFAULT_PORT: u16 = 9090;
const LIMIT: usize = 65_536;
const CONNECT_RETRY: Duration = Duration::from_millis(2_500);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const INITIAL_RETRY_DELAY_MS: u64 = 5;
const MAX_RETRY_DELAY_MS: u64 = 25;
const MARKER: &[u8] = b"CMA-EXEC-1\n";
pub(crate) const EXIT_ERROR: i32 = 70;

pub(crate) fn run_cli(args: &[OsString]) -> Result<(), ()> {
    // SAFETY: SIG_IGN prevents a closed stdout pipe or peer socket from killing
    // the process with SIGPIPE instead of letting it exit cleanly or with code 70.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    let port = parse_port(args)?;
    relay_fds(libc::STDIN_FILENO, libc::STDOUT_FILENO, port, CONNECT_RETRY).map_err(|_| ())
}

fn parse_port(args: &[OsString]) -> Result<u16, ()> {
    let parse = |raw: &OsString| -> Result<u16, ()> {
        let port = raw.to_str().ok_or(())?.parse::<u16>().map_err(|_| ())?;
        (port != 0).then_some(port).ok_or(())
    };
    match args {
        [] => match std::env::var_os("CMA_RUNTIME_PORT") {
            Some(raw) => parse(&raw),
            None => Ok(DEFAULT_PORT),
        },
        [port] => parse(port),
        [flag, port] if flag == "--port" => parse(port),
        _ => Err(()),
    }
}

fn relay_fds(
    stdin_fd: RawFd,
    stdout_fd: RawFd,
    port: u16,
    retry_timeout: Duration,
) -> io::Result<()> {
    let peer = connect_with_retry(stdin_fd, stdout_fd, port, retry_timeout)?;
    peer.set_nodelay(true)?;
    // Consumed by CMA before any HTTP bytes or credentials traverse the stream.
    write_marker(stdout_fd)?;
    peer.set_nonblocking(true)?;
    set_nonblocking(stdin_fd)?;
    set_nonblocking(stdout_fd)?;

    let peer_fd = peer.as_raw_fd();
    let mut incoming = Vec::new();
    let mut outgoing = Vec::new();
    let mut peer_open = true;
    let mut scratch = vec![0_u8; LIMIT];

    while peer_open || !outgoing.is_empty() {
        // Explicit HUP also works on hosts whose poll ignores events=0.
        // Observe cancellation even while either bounded buffer is full.
        let closing = libc::POLLHUP | libc::POLLERR;
        let stdin_events = closing
            | if incoming.len() < LIMIT && peer_open {
                libc::POLLIN
            } else {
                0
            };
        let stdout_events = closing
            | if !outgoing.is_empty() {
                libc::POLLOUT
            } else {
                0
            };
        let mut peer_events = if peer_open && outgoing.len() < LIMIT {
            libc::POLLIN
        } else {
            0
        };
        if !incoming.is_empty() && peer_open {
            peer_events |= libc::POLLOUT;
        }
        let mut fds = [
            libc::pollfd {
                fd: stdin_fd,
                events: stdin_events,
                revents: 0,
            },
            libc::pollfd {
                fd: stdout_fd,
                events: stdout_events,
                revents: 0,
            },
            libc::pollfd {
                fd: if peer_events != 0 { peer_fd } else { -1 },
                events: peer_events,
                revents: 0,
            },
        ];
        // Recheck within one second under backpressure on hosts that do not wake
        // on a newly arrived HUP when only HUP was requested.
        poll_fds(&mut fds, 1000)?;
        let stdin_rev = fds[0].revents;
        let stdout_rev = fds[1].revents;
        let peer_rev = fds[2].revents;
        if (stdin_rev | stdout_rev) & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
            return Ok(());
        }
        if stdin_rev & libc::POLLIN != 0 {
            let space = LIMIT - incoming.len();
            if space > 0 {
                match read_nonblocking(stdin_fd, &mut scratch[..space])? {
                    // Caller cancellation must not leave a detached relay.
                    NonBlocking::Bytes(0) => return Ok(()),
                    NonBlocking::Bytes(n) => incoming.extend_from_slice(&scratch[..n]),
                    NonBlocking::WouldBlock => {}
                }
            }
        }
        if peer_rev & (libc::POLLERR | libc::POLLNVAL) != 0 {
            return Err(io::Error::other("relay peer failed"));
        }
        if peer_open && peer_rev & (libc::POLLIN | libc::POLLHUP) != 0 && outgoing.len() < LIMIT {
            let space = LIMIT - outgoing.len();
            match recv_nonblocking(peer_fd, &mut scratch[..space])? {
                NonBlocking::Bytes(0) => {
                    peer_open = false;
                    incoming.clear();
                }
                NonBlocking::Bytes(n) => outgoing.extend_from_slice(&scratch[..n]),
                NonBlocking::WouldBlock => {}
            }
        }
        if peer_rev & libc::POLLHUP != 0 {
            incoming.clear();
        }
        if peer_rev & libc::POLLOUT != 0 && peer_open && !incoming.is_empty() {
            match send_nonblocking(peer_fd, &incoming)? {
                NonBlocking::Bytes(n) => {
                    incoming.drain(..n);
                }
                NonBlocking::WouldBlock => {}
            }
        }
        if stdout_rev & libc::POLLOUT != 0 && !outgoing.is_empty() {
            match write_nonblocking(stdout_fd, &outgoing)? {
                NonBlocking::Bytes(n) => {
                    outgoing.drain(..n);
                }
                NonBlocking::WouldBlock => {}
            }
        }
    }
    Ok(())
}

fn connect_with_retry(
    stdin_fd: RawFd,
    stdout_fd: RawFd,
    port: u16,
    retry_timeout: Duration,
) -> io::Result<TcpStream> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let deadline = Instant::now() + retry_timeout;
    let mut delay_ms = INITIAL_RETRY_DELAY_MS;
    loop {
        match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(stream) => return Ok(stream),
            Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
                let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                    return Err(error);
                };
                if remaining.is_zero() {
                    return Err(error);
                }
                let wait = Duration::from_millis(delay_ms).min(remaining);
                let wait_ms = i32::try_from(wait.as_millis().max(1)).unwrap_or(i32::MAX);
                let mut fds = [
                    libc::pollfd {
                        fd: stdin_fd,
                        events: libc::POLLHUP | libc::POLLERR,
                        revents: 0,
                    },
                    libc::pollfd {
                        fd: stdout_fd,
                        events: libc::POLLHUP | libc::POLLERR,
                        revents: 0,
                    },
                ];
                poll_fds(&mut fds, wait_ms)?;
                if fds.iter().any(|entry| {
                    entry.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0
                }) {
                    return Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "relay caller closed",
                    ));
                }
                delay_ms = ((delay_ms * 3) / 2)
                    .max(delay_ms + 1)
                    .min(MAX_RETRY_DELAY_MS);
            }
            Err(error) => return Err(error),
        }
    }
}

fn write_marker(stdout_fd: RawFd) -> io::Result<()> {
    let mut remaining = MARKER;
    while !remaining.is_empty() {
        let written = unsafe { libc::write(stdout_fd, remaining.as_ptr().cast(), remaining.len()) };
        if written > 0 {
            remaining = &remaining[written as usize..];
        } else if written < 0 {
            let error = io::Error::last_os_error();
            match error.kind() {
                io::ErrorKind::Interrupted => continue,
                io::ErrorKind::WouldBlock => {
                    let mut fds = [libc::pollfd {
                        fd: stdout_fd,
                        events: libc::POLLOUT | libc::POLLHUP | libc::POLLERR,
                        revents: 0,
                    }];
                    poll_fds(&mut fds, 1000)?;
                    if fds[0].revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
                        return Err(io::Error::new(
                            io::ErrorKind::BrokenPipe,
                            "relay stdout closed",
                        ));
                    }
                }
                _ => return Err(error),
            }
        } else {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "short marker write",
            ));
        }
    }
    Ok(())
}

fn set_nonblocking(fd: RawFd) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn poll_fds(fds: &mut [libc::pollfd], timeout_ms: i32) -> io::Result<()> {
    loop {
        let rc = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout_ms) };
        if rc >= 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

enum NonBlocking {
    Bytes(usize),
    WouldBlock,
}

fn read_nonblocking(fd: RawFd, buf: &mut [u8]) -> io::Result<NonBlocking> {
    nonblocking_io(|| unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) })
}

fn write_nonblocking(fd: RawFd, buf: &[u8]) -> io::Result<NonBlocking> {
    nonblocking_io(|| unsafe { libc::write(fd, buf.as_ptr().cast(), buf.len()) })
}

fn recv_nonblocking(fd: RawFd, buf: &mut [u8]) -> io::Result<NonBlocking> {
    nonblocking_io(|| unsafe { libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), 0) })
}

fn send_nonblocking(fd: RawFd, buf: &[u8]) -> io::Result<NonBlocking> {
    nonblocking_io(|| unsafe { libc::send(fd, buf.as_ptr().cast(), buf.len(), 0) })
}

fn nonblocking_io(mut op: impl FnMut() -> isize) -> io::Result<NonBlocking> {
    loop {
        let rc = op();
        if rc >= 0 {
            return Ok(NonBlocking::Bytes(rc as usize));
        }
        let error = io::Error::last_os_error();
        match error.kind() {
            io::ErrorKind::Interrupted => continue,
            io::ErrorKind::WouldBlock => return Ok(NonBlocking::WouldBlock),
            _ => return Err(error),
        }
    }
}

#[cfg(test)]
#[path = "relay_tests.rs"]
mod tests;
