"""Send TERM to the real runtime acting as PID 1 just after exec on Linux."""

import argparse
import ctypes
import json
import os
from pathlib import Path
import select
import signal
import subprocess
import sys
import tempfile
import time

LIBC = ctypes.CDLL(None, use_errno=True)
TRACE_ME, CONTINUE, DETACH, SET_OPTIONS = 0, 7, 17, 0x4200
TRACE_EXEC, EXIT_KILL, EXEC_EVENT = 0x10, 0x100000, 4
TARGET_NS = 1_570_000
LIMIT_NS = 2_000_000


def ptrace(request, pid=0, data=0):
    if LIBC.ptrace(request, pid, None, data) == -1:
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error))


def trace_stop(pid, expected_signal, event=0):
    _, status = os.waitpid(pid, 0)
    if not os.WIFSTOPPED(status) or os.WSTOPSIG(status) != expected_signal or status >> 16 != event:
        raise RuntimeError(f"unexpected child status at trace stop: {status:#x}")


def trial(binary, directory, control):
    socket = directory / "assign.sock"
    log = directory / "output"
    pid = os.fork()
    if pid == 0:
        try:
            if os.getpid() != 1:
                raise RuntimeError("runtime must be namespace PID 1")
            with log.open("wb") as out:
                os.dup2(out.fileno(), 1)
                os.dup2(out.fileno(), 2)
            env = {"PATH": "/usr/bin:/bin", "CHRONO_RUNTIME_POD_UID": "signal-test-pod",
                   "CHRONO_RUNTIME_BOOTSTRAP_SOCKET": str(socket)}
            ptrace(TRACE_ME)
            os.kill(1, signal.SIGSTOP)
            os.execve(binary, [binary, "--wait-for-assignment"], env)
        except BaseException as error:
            print(repr(error), file=sys.stderr, flush=True)
            os._exit(125)

    fd = os.pidfd_open(pid)
    reaped = False
    try:
        trace_stop(pid, signal.SIGSTOP)
        ptrace(SET_OPTIONS, pid, TRACE_EXEC | EXIT_KILL)
        ptrace(CONTINUE, pid)
        trace_stop(pid, signal.SIGTRAP, EXEC_EVENT)
        # Bracket the release. A counted signal must be within 2 ms even
        # when measured from the earlier edge to the end of the send.
        released = time.monotonic_ns()
        ptrace(DETACH, pid)
        if control:
            deadline = time.monotonic() + 3
            while not socket.is_socket():
                if time.monotonic() >= deadline:
                    raise RuntimeError("control failed to reach assignment")
                time.sleep(0.005)
            time.sleep(0.1)
        else:
            # Yield the CPU to the target before timing the final interval.
            remaining = (released + TARGET_NS - time.monotonic_ns()) / 1e9
            if remaining > 0.0002:
                time.sleep(remaining - 0.0002)
            while time.monotonic_ns() < released + TARGET_NS:
                pass
        signal.pidfd_send_signal(fd, signal.SIGTERM)
        elapsed = time.monotonic_ns() - released
        poll = select.poll()
        poll.register(fd, select.POLLIN)
        timed_out = not poll.poll(3000)
        if timed_out:
            signal.pidfd_send_signal(fd, signal.SIGKILL)
        _, status = os.waitpid(pid, 0)
        reaped = True
        code = os.waitstatus_to_exitcode(status)
        interrupted = "runtime assignment interrupted" in log.read_text(errors="replace")
        # Before assignment the runtime either returns cleanly or reports
        # the specific interrupted assignment. An unrelated exit is a failure.
        return {"offset_us": elapsed / 1000, "exit": code, "timed_out": timed_out,
                "handled": not timed_out and (code == 0 or (code == 2 and interrupted))}
    finally:
        if not reaped:
            try:
                signal.pidfd_send_signal(fd, signal.SIGKILL)
            except ProcessLookupError:
                pass
            try:
                os.waitpid(pid, 0)
            except ChildProcessError:
                pass
        os.close(fd)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--sudo-unshare", action="store_true",
                        help="use sudo only for unshare and drop back to the invoking UID/GID")
    parser.add_argument("--trial", choices=("early", "control"), help=argparse.SUPPRESS)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    if args.trial:
        with tempfile.TemporaryDirectory() as directory:
            result = trial(binary, Path(directory), args.trial == "control")
        print(json.dumps(result))
        return

    ns = ["unshare", "--user", "--map-root-user", "--pid"]
    if args.sudo_unshare:
        ns = ["sudo", "-n", "unshare", "--pid", f"--setgid={os.getgid()}",
              f"--setuid={os.getuid()}"]
    command = [*ns, sys.executable, __file__, str(binary), "--trial"]
    def run(kind):
        line = subprocess.check_output([*command, kind], text=True, timeout=12)
        print(f"{kind} {line.strip()}", flush=True)
        return json.loads(line)

    if not run("control")["handled"]:
        raise SystemExit("the ready control did not handle TERM")
    on_time = []
    for _ in range(60):
        result = run("early")
        if result["offset_us"] <= LIMIT_NS / 1000:
            on_time.append(result)
        if len(on_time) == 20:
            break
    handled = sum(r["handled"] for r in on_time)
    print(f"handled {handled}/{len(on_time)} at <= 2 ms")
    if len(on_time) != 20:
        raise SystemExit("insufficient on-time trials")
    if handled != 20:
        raise SystemExit("early SIGTERM was not handled")


if __name__ == "__main__":
    main()
