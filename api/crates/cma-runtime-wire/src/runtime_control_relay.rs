pub const PROGRAM: &str = "/usr/bin/python3";
pub const NATIVE_PROGRAM: &str = "/usr/local/bin/layer4-runtime";
pub const RELAY_FLAG: &str = "--relay";
pub const RUNTIME_PORT_STR: &str = "9090";
/// formal: no decision — Return the fixed supervisor program, relay flag and port in their command order.
pub fn native_command() -> [&'static str; 3] {
    [NATIVE_PROGRAM, RELAY_FLAG, RUNTIME_PORT_STR]
}
