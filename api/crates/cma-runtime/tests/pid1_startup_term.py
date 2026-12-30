"""Interrupt the real runtime at its first TERM registration on Linux."""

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
TRACE_ME, CONTINUE, DETACH, SYSCALL, SET_OPTIONS = 0, 7, 17, 24, 0x4200
TRACE_EXEC, EXIT_KILL, EXEC_EVENT = 0x10, 0x100000, 4


def ptrace(request, pid=0, data=0):
    if LIBC.ptrace(request, pid, None, data) == -1:
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error))


def trace_stop(pid, expected_signal, event=0):
    _, status = os.waitpid(pid, 0)
    if not os.WIFSTOPPED(status) or os.WSTOPSIG(status) != expected_signal or status >> 16 != event:
        raise RuntimeError(f"unexpected child status at trace stop: {status:#x}")


def stop_at_handler(pid, socket):
    # The loader can take milliseconds before main runs. Stop at the syscall
    # that installs the handler, before the bootstrap socket or any worker.
    status = Path(f"/proc/{pid}/status")
    deadline = time.monotonic() + 3
    while time.monotonic() < deadline:
        ptrace(SYSCALL, pid)
        trace_stop(pid, signal.SIGTRAP)
        fields = dict(line.split(":", 1) for line in status.read_text().splitlines())
        if socket.exists() or int(fields["Threads"]) != 1:
            raise RuntimeError("runtime started initialization before accepting TERM")
        if int(fields["SigCgt"], 16) & (1 << (signal.SIGTERM - 1)):
            return
    raise RuntimeError("runtime did not install the TERM handler")


def trial(binary, directory, kind, require_pid1):
    control = kind == "control"
    socket = directory / "assign.sock"
    log = directory / "output"
    pid = os.fork()
    if pid == 0:
        try:
            if require_pid1 and os.getpid() != 1:
                raise RuntimeError("runtime must be namespace PID 1")
            with log.open("wb") as out:
                os.dup2(out.fileno(), 1)
                os.dup2(out.fileno(), 2)
            env = {"PATH": "/usr/bin:/bin", "CHRONO_RUNTIME_POD_UID": "signal-test-pod",
                   "CHRONO_RUNTIME_BOOTSTRAP_SOCKET": str(socket)}
            ptrace(TRACE_ME)
            os.kill(os.getpid(), signal.SIGSTOP)
            option = "--assign-runtime" if kind == "command" else "--wait-for-assignment"
            os.execve(binary, [binary, option], env)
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
        if control:
            ptrace(DETACH, pid)
            deadline = time.monotonic() + 3
            while not socket.is_socket():
                if time.monotonic() >= deadline:
                    raise RuntimeError("control failed to reach assignment")
                time.sleep(0.005)
            time.sleep(0.1)
        else:
            stop_at_handler(pid, socket)
        signal.pidfd_send_signal(fd, signal.SIGTERM)
        if not control:
            ptrace(DETACH, pid)
        poll = select.poll()
        poll.register(fd, select.POLLIN)
        timed_out = not poll.poll(3000)
        if timed_out:
            signal.pidfd_send_signal(fd, signal.SIGKILL)
        _, status = os.waitpid(pid, 0)
        reaped = True
        code = os.waitstatus_to_exitcode(status)
        interrupted = "runtime assignment interrupted" in log.read_text(errors="replace")
        if kind == "command":
            return {"exit": code, "timed_out": timed_out,
                    "handled": not timed_out and code == -signal.SIGTERM}
        # Before assignment the runtime either returns cleanly or reports
        # the specific interrupted assignment. An unrelated exit is a failure.
        return {"exit": code, "timed_out": timed_out,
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
    parser.add_argument("--ordinary-child", action="store_true",
                        help="exercise the same startup boundary without a PID namespace")
    parser.add_argument("--trial", choices=("early", "control", "command"), help=argparse.SUPPRESS)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    if args.trial:
        with tempfile.TemporaryDirectory() as directory:
            result = trial(binary, Path(directory), args.trial, not args.ordinary_child)
        print(json.dumps(result))
        return

    ns = ["unshare", "--user", "--map-root-user", "--pid"]
    if args.sudo_unshare:
        ns = ["sudo", "-n", "unshare", "--pid", f"--setgid={os.getgid()}",
              f"--setuid={os.getuid()}"]

    def run(kind):
        # Helpers run outside PID 1 and must retain default TERM handling.
        command = [sys.executable, __file__, str(binary), "--trial", kind]
        if args.ordinary_child or kind == "command":
            command.append("--ordinary-child")
        else:
            command = [*ns, *command]
        line = subprocess.check_output(command, text=True, timeout=12)
        print(f"{kind} {line.strip()}", flush=True)
        return json.loads(line)

    if not run("control")["handled"]:
        raise SystemExit("the ready control did not handle TERM")
    for _ in range(20):
        if not run("early")["handled"]:
            raise SystemExit("early SIGTERM was not handled")
    if not run("command")["handled"]:
        raise SystemExit("non-serving command failed to redeliver SIGTERM")


if __name__ == "__main__":
    main()
