//! Listener identity, descriptor publication and display connection rules.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("transport_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(flags => ensures listener_open_flags_rule(path, no_follow, close_on_exec, flags)))]
pub fn listener_open_flags(path: i32, no_follow: i32, close_on_exec: i32) -> i32 {
    path | no_follow | close_on_exec
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures listener_descriptor_rule(observed, selected)))]
pub fn listener_descriptor(observed: i32) -> Option<i32> {
    if observed < 0 {
        None
    } else {
        Some(observed)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accept => ensures listener_socket_mode_rule(mode, kind, socket, accept)))]
pub fn listener_socket_mode(mode: u32, kind: u32, socket: u32) -> bool {
    mode & kind == socket
}

#[cfg_attr(verus_keep_ghost, verus_spec(peer => ensures listener_peer_observed_rule(pid, ticks, peer)))]
pub fn listener_peer_observed(pid: i32, ticks: Option<u64>) -> Option<(i32, u64)> {
    match ticks {
        Some(ticks) => Some((pid, ticks)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(flags => ensures token_map_flags_rule(close_on_exec, sealing, flags)))]
pub fn token_map_flags(close_on_exec: u32, sealing: u32) -> u32 {
    close_on_exec | sealing
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct TokenMapRecord<'a> {
    pub token: &'a str,
    pub separator: &'static str,
    pub destination: &'a str,
    pub end: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures token_map_record_rule(token, destination, record)))]
pub fn token_map_record<'a>(token: &'a str, destination: &'a str) -> TokenMapRecord<'a> {
    TokenMapRecord {
        token,
        separator: ": unix_socket:",
        destination,
        end: "\n",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TokenMapEffect {
    Resize(u64),
    WriteAt(u64),
    Seal(i32),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures token_map_effects_rule(write, grow, shrink, seal, plan)))]
pub fn token_map_effects(write: i32, grow: i32, shrink: i32, seal: i32) -> [TokenMapEffect; 3] {
    [
        TokenMapEffect::Resize(0),
        TokenMapEffect::WriteAt(0),
        TokenMapEffect::Seal(write | grow | shrink | seal),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct DescriptorEndpoint {
    pub prefix: &'static str,
    pub process: u32,
    pub separator: &'static str,
    pub descriptor: i32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(endpoint => ensures descriptor_endpoint_rule(pid, fd, endpoint)))]
pub fn descriptor_endpoint(pid: u32, fd: i32) -> DescriptorEndpoint {
    DescriptorEndpoint {
        prefix: "/proc/",
        process: pid,
        separator: "/fd/",
        descriptor: fd,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DISPLAY_URL: &str = "ws://127.0.0.1:6080/websockify";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DisplayDestination<B, U> {
    Guarded { binding: B, url: &'static str },
    Configured(U),
}

#[cfg_attr(verus_keep_ghost, verus_spec(destination => ensures display_destination_rule(binding, configured, destination)))]
pub fn display_destination<B, U>(binding: Option<B>, configured: U) -> DisplayDestination<B, U> {
    match binding {
        Some(binding) => DisplayDestination::Guarded {
            binding,
            url: DISPLAY_URL,
        },
        None => DisplayDestination::Configured(configured),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct DisplayHandshake<U, T> {
    pub url: U,
    pub credential: T,
    pub header: &'static str,
    pub sensitive: bool,
    pub message_limit: usize,
    pub frame_limit: usize,
}

#[cfg_attr(verus_keep_ghost, verus_spec(handshake => ensures display_handshake_rule(url, token, handshake)))]
pub fn display_handshake<U, T>(url: U, token: T) -> DisplayHandshake<U, T> {
    DisplayHandshake {
        url,
        credential: token,
        header: "host",
        sensitive: true,
        message_limit: 8 * 1024 * 1024,
        frame_limit: 8 * 1024 * 1024,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(upgrade => ensures display_upgrade_rule(observed, upgrade)))]
pub fn display_upgrade<S, R, E>(observed: Result<(S, R), E>) -> Result<S, ()> {
    match observed {
        Ok((socket, _)) => Ok(socket),
        Err(_) => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(connection => ensures display_within_deadline_rule(observed, timeout, connection)))]
pub fn display_within_deadline<S, E, T>(
    observed: Result<Result<S, E>, T>,
    timeout: E,
) -> Result<S, E> {
    match observed {
        Ok(connection) => connection,
        Err(_) => Err(timeout),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ListenerBackend<B> {
    Reuse(B),
    Discover(&'static str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures listener_backend_rule(retained, plan)))]
pub fn listener_backend<B>(retained: Option<B>) -> ListenerBackend<B> {
    match retained {
        Some(backend) => ListenerBackend::Reuse(backend),
        None => ListenerBackend::Discover("rfb.sock"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ListenerPublication<P> {
    pub directory: P,
    pub ready_marker: &'static str,
    pub proxy_socket: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures listener_publication_rule(directory, plan)))]
pub fn listener_publication<P>(directory: P) -> ListenerPublication<P> {
    ListenerPublication {
        directory,
        ready_marker: "token-ready",
        proxy_socket: "display.sock",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(create => ensures listener_ready_marker_rule(exists, marker, create)))]
pub fn listener_ready_marker<P>(exists: bool, marker: P) -> Option<P> {
    if exists {
        None
    } else {
        Some(marker)
    }
}
