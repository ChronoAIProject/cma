"""Offline recovery against retained and custodian-owned Agent process trees."""
import json
import os
import shutil
import signal
import time
import unittest
from unittest.mock import patch

from recovery_test import AGENT, Fixture, JOURNAL, OP, m


class SlotCustodian(Fixture):
    def setUp(self):
        super().setUp()
        self.proc = self.root / "proc"
        self.cwd = self.root / "ws/.worktrees/agent"
        self.cwd.mkdir(parents=True)
        self.runtime_bin = self.root / "layer4-runtime"
        self.bridge = self.root / "codex-acp"
        self.native = self.root / "codex"
        for path in (self.runtime_bin, self.bridge, self.native):
            path.write_bytes(path.name.encode())
        self.add_process(1, 0, 1, self.runtime_bin, [], agent=False)
        self.add_process(10, 1, 10, self.runtime_bin, ["--agent-slot-custodian"])
        self.add_process(20, 10, 10, self.bridge, [])
        self.add_process(30, 20, 10, self.native, ["app-server"])
        self.pipe(1, 7, 20, 101)
        self.pipe(20, 7, 30, 102)
        (self.proc / "stat").write_text(f"btime {int(time.time()) - 100}\n")
        (self.proc / "uptime").write_text("100.0 100.0\n")
        patch.dict(m.__dict__, PROC=str(self.proc), RUNTIME_PATH=str(self.runtime_bin),
                   DIRECT_BRIDGE_PATH=str(self.bridge), DIRECT_NATIVES={m.sha(b"codex")}).start()

    def add_process(self, pid, parent, sid, exe, args, agent=True):
        path = self.proc / str(pid)
        (path / "fd").mkdir(parents=True)
        (path / "fdinfo").mkdir()
        # /proc/stat fields 3 through 22, including group, session and start.
        fields = ["S", parent, pid, sid] + [0] * 15 + [pid * 100]
        (path / "stat").write_text(f"{pid} (fixture) " + " ".join(map(str, fields)))
        (path / "exe").symlink_to(exe)
        (path / "cmdline").write_bytes(b"\0".join(os.fsencode(x) for x in [exe, *args]) + b"\0")
        (path / "environ").write_bytes(f"CODEX_HOME={self.home}\0".encode() if agent else b"")
        (path / "cwd").symlink_to(self.cwd)

    def pipe(self, writer, fd, reader, inode):
        for pid, descriptor, mode in ((writer, fd, "01"), (reader, 0, "00")):
            path = self.proc / str(pid)
            (path / "fd" / str(descriptor)).symlink_to(f"pipe:[{inode}]")
            (path / "fdinfo" / str(descriptor)).write_text(f"flags:\t{mode}\n")

    def inspect(self):
        return m.inspect({"action": "inspect", "runtime": self.runtime, "agents": [AGENT]})["plan"]

    def test_inspect_and_quiesce_pin_bridge_and_wait_for_custodian(self):
        plan = self.inspect()
        tree, = plan["topology"]
        self.assertEqual((tree["custodianPid"], tree["bridgePid"], tree["nativePid"]), (10, 20, 30))
        self.assertEqual([p["pid"] for p in tree["processes"]], [10, 20, 30])
        request = {"expectedPlan": plan, "runtime": self.runtime, "agents": [AGENT], "operationId": OP}

        def bridge_exits(fd, sig):
            self.assertEqual(sig, signal.SIGTERM)
            self.terminal()
            for pid in (20, 30):
                shutil.rmtree(self.proc / str(pid))
            self.assertFalse(m.absent(plan, m.inventory()))

        def custodian_exits(_):
            journal = json.loads((self.root / ".cma/recovery" / JOURNAL).read_bytes())
            self.assertEqual(journal["status"], "admitted")
            shutil.rmtree(self.proc / "10")

        with patch.object(os, "pidfd_open", create=True, return_value=os.open(os.devnull, os.O_RDONLY)) as opened, \
             patch.object(signal, "pidfd_send_signal", create=True, side_effect=bridge_exits) as signaled, \
             patch.object(time, "sleep", side_effect=custodian_exits) as waited:
            result = m.quiesce(request)
            self.assertEqual(result["status"], "quiesced")
            self.assertEqual(m.quiesce(request), result)
            opened.assert_called_once_with(20, 0)
            signaled.assert_called_once()
            waited.assert_called_once()

    def test_tree_exit_without_native_settlement_holds_journal(self):
        plan = self.inspect()
        for pid in (10, 20, 30):
            shutil.rmtree(self.proc / str(pid))
        request = {"expectedPlan": plan, "runtime": self.runtime, "agents": [AGENT], "operationId": OP}
        with patch.object(os, "pidfd_open", create=True, side_effect=ProcessLookupError), \
             patch.object(signal, "pidfd_send_signal", create=True) as signaled:
            with self.assertRaisesRegex(m.Refused, "^native_turn_unsettled$"):
                m.quiesce(request)
            signaled.assert_not_called()
        journal = json.loads((self.root / ".cma/recovery" / JOURNAL).read_bytes())
        self.assertEqual(journal["status"], "admitted")
        self.assertEqual(self.history.read_bytes(), self.initial)

    def test_supervisor_is_exclusive_writer_to_wrapped_bridge(self):
        plan = self.inspect()
        (self.proc / "30/fd/8").symlink_to("pipe:[101]")
        (self.proc / "30/fdinfo/8").write_text("flags:\t01\n")
        with self.assertRaisesRegex(m.Refused, "^stdin_owner_mismatch$"):
            self.inspect()
        with self.assertRaisesRegex(m.Refused, "^stdin_owner_mismatch$"):
            m.validate_live(plan, False)

    def test_node_launcher_under_retained_and_custodian_bridges(self):
        node = self.root / "node"
        node.write_bytes(b"node")
        launcher_path = "/usr/local/lib/node_modules/@openai/codex/bin/codex.js"
        script = self.root / "bridge.js"
        script.write_bytes(b"bridge")
        self.add_process(25, 20, 10, node, [launcher_path, "app-server"])
        real_readlink, real_digest = os.readlink, m.digest_file

        def readlink(path, *args, **kwargs):
            target = real_readlink(path, *args, **kwargs)
            return "/usr/local/bin/node" if target == str(node) else target

        def digest(path, *args):
            return m.LAUNCHER if path == launcher_path else real_digest(path, *args)

        with patch.object(os, "readlink", side_effect=readlink), \
             patch.dict(m.__dict__, digest_file=digest, BRIDGE_PATH=str(script), BRIDGES={m.sha(b"bridge")},
                        LAUNCHER_NATIVES={m.LAUNCHER: {m.sha(b"codex")}}):
            for wrapped in (True, False):
                sid = 10 if wrapped else 20
                if not wrapped:
                    shutil.rmtree(self.proc / "10")
                for pid, parent in ((20, 10 if wrapped else 1), (25, 20), (30, 25)):
                    stat = self.proc / str(pid) / "stat"
                    fields = stat.read_text().split()
                    fields[3], fields[5] = str(parent), str(sid)
                    stat.write_text(" ".join(fields))
                for exe, argv in ((self.bridge, [self.bridge]), (node, [node, script])):
                    with self.subTest(wrapped=wrapped, bridge=exe.name):
                        (self.proc / "20/exe").unlink()
                        (self.proc / "20/exe").symlink_to(exe)
                        (self.proc / "20/cmdline").write_bytes(b"\0".join(map(os.fsencode, argv)) + b"\0")
                        plan = self.inspect()
                        tree, = plan["topology"]
                        self.assertEqual((tree["bridgePid"], tree["launcherPid"], tree["nativePid"]), (20, 25, 30))
                        self.assertEqual("custodianPid" in tree, wrapped)
                        self.assertEqual("bridgeStdin" in tree, wrapped)
                        m.validate_live(plan, False)

    def test_extra_runtime_under_native_refused(self):
        self.add_process(40, 30, 10, self.runtime_bin, ["--agent-slot-custodian"])
        with self.assertRaisesRegex(m.Refused, "^supervisor_identity$"):
            self.inspect()

    def test_custodian_role_and_home_are_required(self):
        for name, invalid in (("cmdline", os.fsencode(self.runtime_bin) + b"\0--agent-slot-custodian\0extra\0"),
                              ("environ", b"CODEX_HOME=/other\0")):
            path = self.proc / "10" / name
            original = path.read_bytes()
            with self.subTest(name=name), self.assertRaises(m.Refused):
                path.write_bytes(invalid)
                self.inspect()
            path.write_bytes(original)
        (self.proc / "20/environ").write_bytes(b"CODEX_HOME=/other\0")
        with self.assertRaises(m.Refused):
            self.inspect()

    def test_custodian_launch_directory_can_be_worktree_or_agent_home(self):
        cwd = self.proc / "10/cwd"
        cwd.unlink()
        cwd.symlink_to(self.home)
        self.assertEqual(self.inspect()["topology"][0]["custodianPid"], 10)
        cwd.unlink()
        cwd.symlink_to(self.root)
        with self.assertRaisesRegex(m.Refused, "^cwd_mismatch$"):
            self.inspect()

    def test_bridge_must_share_session_and_be_sole_child(self):
        path = self.proc / "20/stat"
        original = path.read_text()
        path.write_text(original.replace("S 10 20 10 ", "S 10 20 20 "))
        with self.assertRaises(m.Refused):
            self.inspect()
        path.write_text(original)
        self.add_process(40, 10, 10, self.native, [])
        with self.assertRaises(m.Refused):
            self.inspect()

    def test_wrapped_bridge_must_lead_its_process_group_at_signal(self):
        plan = self.inspect()
        path = self.proc / "20/stat"
        path.write_text(path.read_text().replace("S 10 20 10 ", "S 10 10 10 "))
        with self.assertRaisesRegex(m.Refused, "^bridge_topology$"):
            self.inspect()
        with self.assertRaisesRegex(m.Refused, "^bridge_topology$"):
            m.validate_live(plan, False)

    def test_changed_custodian_and_new_sibling_refused_before_signal(self):
        plan = self.inspect()
        with patch.object(os, "pidfd_open", create=True, side_effect=lambda *_: os.open(os.devnull, os.O_RDONLY)), \
             patch.object(signal, "pidfd_send_signal", create=True) as signaled:
            path = self.proc / "10/cmdline"
            original = path.read_bytes()
            path.write_bytes(original + b"extra\0")
            with self.assertRaisesRegex(m.Refused, "^process_changed$"):
                m.send_eof(plan, plan["topology"][0])
            path.write_bytes(original)
            self.add_process(40, 10, 10, self.native, [])
            with self.assertRaisesRegex(m.Refused, "^unowned_process$"):
                m.send_eof(plan, plan["topology"][0])
            signaled.assert_not_called()


if __name__ == "__main__":
    unittest.main()
