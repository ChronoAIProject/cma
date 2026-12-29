"""Forward rustc output, adding its compilation target to each diagnostic."""

import json
import subprocess
import sys


def tag(line, target):
    if not line.startswith(b"{"):
        return line
    try:
        message = json.loads(line)
    except (json.JSONDecodeError, UnicodeDecodeError):
        return line
    if message.get("$message_type") != "diagnostic":
        return line
    # Cargo forwards the diagnostic fields. Its outer target identifies the
    # Rust source target, which both host and target units can share.
    message["cma_boundary_target"] = target
    return json.dumps(message).encode() + b"\n"


def main(args):
    target = args[args.index("--target") + 1] if "--target" in args else None
    # Preserve Cargo's jobserver descriptors and rustc's standard input/output.
    with subprocess.Popen(args, stderr=subprocess.PIPE, close_fds=False) as compiler:
        for line in compiler.stderr:
            sys.stderr.buffer.write(tag(line, target))
            sys.stderr.buffer.flush()
        return compiler.wait()


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
