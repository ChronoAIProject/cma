use cma_runtime_wire::runtime_control_relay::{command, matches_command_line, native_command};
use sha2::{Digest, Sha256};

#[test]
fn relay_keeps_exact_argument_framing() {
    assert_eq!(
        native_command(),
        ["/usr/local/bin/layer4-runtime", "--relay", "9090"]
    );
    assert!(matches_command_line(
        b"/usr/local/bin/layer4-runtime\0--relay\x009090\0"
    ));
    for bytes in [
        b"/usr/local/bin/layer4-runtime\0--relay\x009090".as_slice(),
        b"/usr/local/bin/layer4-runtime\0--relay\x009090\0\0",
        b"/usr/local/bin/layer4-runtime\0--relay\x009091\0",
        b"/usr/bin/python3\0-I\0-u\0-c\0print(1)\0",
    ] {
        assert!(!matches_command_line(bytes));
    }

    let [interpreter, isolated, unbuffered, code, script] = command();
    assert_eq!(
        [interpreter, isolated, unbuffered, code],
        ["/usr/bin/python3", "-I", "-u", "-c"]
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(script.as_bytes())),
        "66e1dca68df192e2187ed711ae5c4de19dfe4cab0d9f1ed50a866b37306d5287"
    );
    let mut wire = b"/usr/bin/python3\0-I\0-u\0-c\0".to_vec();
    wire.extend_from_slice(script.as_bytes());
    wire.push(0);
    assert!(matches_command_line(&wire));
    assert!(!matches_command_line(&wire[..wire.len() - 1]));
    let mut extra_argument = wire.clone();
    extra_argument.extend_from_slice(b"extra\0");
    assert!(!matches_command_line(&extra_argument));
    let mut wrong_flag = wire;
    wrong_flag[b"/usr/bin/python3\0-".len()] = b'i';
    assert!(!matches_command_line(&wrong_flag));
}
