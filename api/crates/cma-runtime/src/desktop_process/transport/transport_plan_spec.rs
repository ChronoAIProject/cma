verus! {

pub open spec fn listener_open_flags_rule(path: i32, no_follow: i32, close_on_exec: i32, flags: i32) -> bool {
    flags == (path | no_follow | close_on_exec)
}

pub open spec fn listener_descriptor_rule(observed: i32, selected: Option<i32>) -> bool {
    &&& (selected is None) <==> observed < 0
    &&& selected matches Some(fd) ==> fd == observed
}

pub open spec fn listener_socket_mode_rule(mode: u32, kind: u32, socket: u32, accept: bool) -> bool {
    accept <==> (mode & kind) == socket
}

pub open spec fn listener_peer_observed_rule(pid: i32, ticks: Option<u64>, peer: Option<(i32, u64)>) -> bool {
    &&& (peer is None) <==> ticks is None
    &&& peer matches Some((peer_pid, stamp)) ==> peer_pid == pid && ticks == Some(stamp)
}

pub open spec fn token_map_flags_rule(close_on_exec: u32, sealing: u32, flags: u32) -> bool {
    flags == (close_on_exec | sealing)
}

pub open spec fn token_map_record_rule(token: &str, destination: &str, record: TokenMapRecord<'_>) -> bool {
    &&& record.token@ == token@
    &&& record.separator@ == ": unix_socket:"@
    &&& record.destination@ == destination@
    &&& record.end@ == "\n"@
}

pub open spec fn token_map_effects_rule(write: i32, grow: i32, shrink: i32, seal: i32, plan: [TokenMapEffect; 3]) -> bool {
    &&& plan@[0] == TokenMapEffect::Resize(0)
    &&& plan@[1] == TokenMapEffect::WriteAt(0)
    &&& plan@[2] == TokenMapEffect::Seal(write | grow | shrink | seal)
}

pub open spec fn descriptor_endpoint_rule(pid: u32, fd: i32, endpoint: DescriptorEndpoint) -> bool {
    &&& endpoint.prefix@ == "/proc/"@
    &&& endpoint.process == pid
    &&& endpoint.separator@ == "/fd/"@
    &&& endpoint.descriptor == fd
}

pub open spec fn display_destination_rule<B, U>(binding: Option<B>, configured: U, destination: DisplayDestination<B, U>) -> bool {
    &&& destination matches DisplayDestination::Guarded { binding: retained, url }
        ==> binding == Some(retained) && url@ == "ws://127.0.0.1:6080/websockify"@
    &&& destination matches DisplayDestination::Configured(url) ==> binding is None && url == configured
}

pub open spec fn display_handshake_rule<U, T>(url: U, token: T, handshake: DisplayHandshake<U, T>) -> bool {
    &&& handshake.url == url
    &&& handshake.credential == token
    &&& handshake.header@ == "host"@
    &&& handshake.sensitive
    &&& handshake.message_limit == 8388608
    &&& handshake.frame_limit == 8388608
}

pub open spec fn display_upgrade_rule<S, R, E>(observed: Result<(S, R), E>, upgrade: Result<S, ()>) -> bool {
    &&& observed is Err ==> upgrade == Err(())
    &&& observed matches Ok((original, _)) ==> upgrade == Ok(original)
}

pub open spec fn display_within_deadline_rule<S, E, T>(observed: Result<Result<S, E>, T>, timeout: E, connection: Result<S, E>) -> bool {
    &&& observed matches Ok(completed) ==> connection == completed
    &&& observed is Err ==> connection == Err(timeout)
}

pub open spec fn listener_backend_rule<B>(retained: Option<B>, plan: ListenerBackend<B>) -> bool {
    &&& plan matches ListenerBackend::Reuse(backend) ==> retained == Some(backend)
    &&& plan matches ListenerBackend::Discover(name) ==> retained is None && name@ == "rfb.sock"@
}

pub open spec fn listener_publication_rule<P>(directory: P, plan: ListenerPublication<P>) -> bool {
    &&& plan.directory == directory
    &&& plan.ready_marker@ == "token-ready"@
    &&& plan.proxy_socket@ == "display.sock"@
}

pub open spec fn listener_ready_marker_rule<P>(exists: bool, marker: P, create: Option<P>) -> bool {
    &&& (create is None) <==> exists
    &&& create matches Some(path) ==> path == marker
}

}
