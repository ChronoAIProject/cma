"""Run the installed launcher scripts against synthetic desktop commands."""

import os, shlex, shutil, signal, stat, subprocess, sys, tempfile, time
from pathlib import Path


def executable(path, text):
    path.write_text(text); path.chmod(0o700)


def relocate(script, tools):
    return (
        script.replace("/tmp/", "${CMA_FIXTURE_TMP}/")
        .replace("/usr/local/bin/cma-omarchy-inner-session", shlex.quote(str(tools / "inner")))
        .replace("OMARCHY_PATH=/usr/share/omarchy", 'OMARCHY_PATH="${CMA_FIXTURE_OMARCHY:-/usr/share/omarchy}"')
        .replace("export PATH=/home/cma/.local/bin:/usr/local/bin:/usr/share/omarchy/bin:/usr/bin", 'export PATH="$CMA_FIXTURE_BIN:$PATH"')
    )


def wait_for(path, process):
    deadline = time.monotonic() + 5
    while not path.exists() and process.poll() is None and time.monotonic() < deadline: time.sleep(0.02)
    assert path.exists(), (path, process.poll())


def stop(process):
    try: os.killpg(process.pid, signal.SIGTERM); process.wait(3)
    except ProcessLookupError: pass
    except subprocess.TimeoutExpired: os.killpg(process.pid, signal.SIGKILL); process.wait(3)


def launch_twice(outer, inner):
    with tempfile.TemporaryDirectory(prefix="cma-omarchy-test-") as temporary:
        root = Path(temporary); tools, home, local = (root / n for n in ("bin", "home", "local"))
        tools.mkdir(); local.mkdir(); (local / "cma-omarchy-ready").touch()
        (home / ".config/omarchy").mkdir(parents=True); (home / ".config/omarchy/shell.json").touch()
        theme_root = home / ".local/state/omarchy/current"; theme_dir = theme_root / "theme"; theme_dir.mkdir(parents=True)
        (theme_root / "theme.name").write_text("user-custom\n")
        # Legacy/custom theme without colors.toml must still be preserved untouched.
        (theme_dir / "hyprland.lua").write_text("-- custom user theme\n")
        executable(tools / "session", relocate(outer, tools)); executable(tools / "inner", relocate(inner, tools))
        executable(tools / "omarchy-theme-set", '#!/bin/sh\necho unexpected-theme-set > "$CMA_FIXTURE_TMP/unexpected-theme-set"\nexit 99\n')
        for name in ("Xvfb", "Hyprland"): executable(tools / name, "#!/bin/sh\nexec sleep 300\n")
        for name in ("xdpyinfo", "hyprctl", "xwininfo", "xprop"): executable(tools / name, "#!/bin/sh\nexit 0\n")
        executable(tools / "xdotool", '#!/bin/sh\n[ "$1" != search ] || echo 1\n')
        executable(tools / "dbus-run-session", '#!/bin/sh\nshift\nexec "$@"\n')
        executable(tools / "python3", '#!/bin/sh\ncase "$1" in -) cat >/dev/null;; *cma-desktop-browser) exec sleep 300;; esac\n')
        executable(tools / "labwc", """#!/bin/sh
exec "$CMA_FIXTURE_PYTHON" -c '
import os, socket, time
from pathlib import Path
address = Path(os.environ["XDG_RUNTIME_DIR"]) / "wayland-0"
if address.is_socket():
    marker = Path(os.environ["CMA_FIXTURE_TMP"]) / "stale-wayland-probed"
    while not marker.exists(): time.sleep(0.02)
    address.unlink()
with socket.socket(socket.AF_UNIX) as listener: listener.bind(str(address)); listener.listen(); time.sleep(300)
'
""")
        executable(tools / "wlr-randr", """#!/bin/sh
exec "$CMA_FIXTURE_PYTHON" -c '
import os, socket, sys
from pathlib import Path
address = Path(os.environ["XDG_RUNTIME_DIR"]) / os.environ["WAYLAND_DISPLAY"]
with socket.socket(socket.AF_UNIX) as connection:
    try: connection.connect(str(address))
    except ConnectionRefusedError: (Path(os.environ["CMA_FIXTURE_TMP"]) / "stale-wayland-probed").touch(); sys.exit("failed to connect to display")
'
""")
        executable(tools / "jq", '#!/bin/sh\ncase "$*" in *instance*) echo fixture-instance;; *chromium*) if [ ! -f "$CMA_FIXTURE_TMP/finish-chromium" ]; then touch "$CMA_FIXTURE_TMP/chromium-blocked"; exit 1; fi;; esac\n')
        executable(tools / "wayvnc", '#!/bin/sh\nwhile [ "$#" -gt 1 ]; do if [ "$1" = --unix-socket ]; then echo "$2" > "$CMA_FIXTURE_TMP/rfb-listener.pending"; mv "$CMA_FIXTURE_TMP/rfb-listener.pending" "$CMA_FIXTURE_TMP/rfb-listener"; exec sleep 300; fi; shift; done\nexit 1\n')
        executable(tools / "vncviewer", '#!/bin/sh\nfor destination do :; done\necho "$destination" > "$CMA_FIXTURE_TMP/viewer-target.pending"\nmv "$CMA_FIXTURE_TMP/viewer-target.pending" "$CMA_FIXTURE_TMP/viewer-target"\nexec sleep 300\n')
        executable(tools / "websockify", '#!/bin/sh\ntest "$2" = --token-plugin=ReadOnlyTokenFile || exit 1\nfor arg do case "$arg" in --unix-listen=*) listener=${arg#*=}; test -f "${listener%/*}/omarchy-ready" || touch "$CMA_FIXTURE_TMP/proxy-before-ready"; echo "$listener" > "$CMA_FIXTURE_TMP/proxy-started.pending"; mv "$CMA_FIXTURE_TMP/proxy-started.pending" "$CMA_FIXTURE_TMP/proxy-started";; esac; done\nexec sleep 300\n')
        for attempt in (1, 2):
            for name in ("chromium-blocked", "finish-chromium", "proxy-started", "proxy-before-ready", "rfb-listener", "viewer-target", "stale-wayland-probed"):
                (local / name).unlink(missing_ok=True)
            if attempt == 2: assert (local / "cma-desktop-runtime/wayland-0").is_socket()
            generation = root / f"generation-{attempt}"; generation.mkdir(mode=0o700)
            env = dict(os.environ, HOME=str(home), PATH=f'{tools}:{os.environ["PATH"]}', CMA_FIXTURE_BIN=str(tools), CMA_FIXTURE_TMP=str(local), CMA_FIXTURE_PYTHON=sys.executable, CMA_DESKTOP_GENERATION_DIR=str(generation), CMA_DESKTOP_TOKEN_FILE=str(generation / "synthetic-token-source"), CMA_DESKTOP_TOKEN=f"{attempt:032x}")
            with (local / "launcher-output").open("wb") as log:
                process = subprocess.Popen([str(tools / "session")], env=env, stdout=log, stderr=log, start_new_session=True)
                try:
                    # The compositor probe can run before either background stub publishes its target.
                    wait_for(local / "rfb-listener", process)
                    wait_for(local / "viewer-target", process)
                    assert (local / "rfb-listener").read_text().strip() == str(generation / "rfb.sock")
                    assert (local / "viewer-target").read_text().strip() == str(generation / "rfb.sock")
                    if attempt == 2: assert (root / "generation-1/omarchy-ready").is_file() and (local / "stale-wayland-probed").is_file()
                    # Observe a fresh browser probe with the token available but Chromium still blocked.
                    (generation / "token-ready").touch()
                    (local / "chromium-blocked").unlink(missing_ok=True)
                    wait_for(local / "chromium-blocked", process)
                    assert process.poll() is None and not (local / "proxy-started").exists() and not (generation / "omarchy-ready").exists()
                    (local / "finish-chromium").touch(); wait_for(local / "proxy-started", process)
                    assert not (local / "proxy-before-ready").exists()
                    assert (generation / "omarchy-ready").is_file() and (local / "proxy-started").read_text().strip() == str(generation / "display.sock")
                    assert (theme_root / "theme.name").read_text() == "user-custom\n" and (theme_dir / "hyprland.lua").read_text() == "-- custom user theme\n"
                    assert not (local / "unexpected-theme-set").exists()
                except Exception:
                    sys.stderr.write((local / "launcher-output").read_text()[-4000:])
                    if (local / "cma-omarchy.log").exists(): sys.stderr.write("\n--- cma-omarchy.log ---\n" + (local / "cma-omarchy.log").read_text()[-4000:])
                    raise
                finally: stop(process)


def write_synthetic_omarchy(omarchy_root, *, include_colors=True):
    theme_src = omarchy_root / "themes/tokyo-night"; (theme_src / "backgrounds").mkdir(parents=True)
    (theme_src / "backgrounds/0-wall.png").write_bytes(b"PNG")
    if include_colors:
        (theme_src / "colors.toml").write_text('mode = "dark"\naccent = "#7aa2f7"\nbackground = "#1a1b26"\nforeground = "#a9b1d6"\nred = "#f7768e"\nyellow = "#e0af68"\ngreen = "#9ece6a"\ncyan = "#449dab"\nblue = "#7aa2f7"\nmagenta = "#ad8ee6"\n')
    (theme_src / "neovim.lua").write_text("-- static theme neovim\n")
    (theme_src / "shell.lock.toml").write_text('text = "#a9b1d6"\nborder = "#a9b1d6"\n')
    tpl_dir = omarchy_root / "default/themed"; tpl_dir.mkdir(parents=True)
    (tpl_dir / "hyprland.lua.tpl").write_text('active = {{ hypr_gradient hyprland_active_border accent }}\ninactive = {{ hypr_gradient hyprland_inactive_border rgba(595959aa) }}\n')
    (tpl_dir / "shell.toml.tpl").write_text('[bar]\nbackground = "{{ background }}"\nactive-border = "{{ shell_gradient hyprland_active_border accent }}"\n\n[lock]\nplaceholder = "{{ mix foreground background 34% }}"\n\n[image-picker]\ntext = "{{ foreground }}"\n')
    (tpl_dir / "foot.ini.tpl").write_bytes(b"bg={{ background_strip }}\r\nrgb={{ background_rgb }}\r\n")
    (tpl_dir / "neovim.lua.tpl").write_text("-- template neovim should not overwrite\n")


def setup_theme_harness(root, outer, inner):
    tools, home, local = (root / name for name in ("bin", "home", "local"))
    tools.mkdir(); local.mkdir(); (home / ".config/omarchy").mkdir(parents=True); (home / ".config/omarchy/shell.json").write_text("{}")
    executable(tools / "session", relocate(outer, tools)); executable(tools / "inner", relocate(inner, tools))
    executable(tools / "omarchy-theme-set", '#!/bin/sh\necho unexpected > "$CMA_FIXTURE_TMP/called-theme-set"\nexit 99\n')
    for name in ("Xvfb", "Hyprland"): executable(tools / name, "#!/bin/sh\nexec sleep 300\n")
    for name in ("xdpyinfo", "hyprctl", "xwininfo", "xprop", "wlr-randr"): executable(tools / name, "#!/bin/sh\nexit 0\n")
    executable(tools / "xdotool", '#!/bin/sh\n[ "$1" != search ] || echo 1\n')
    executable(tools / "dbus-run-session", '#!/bin/sh\nshift\nexec "$@"\n')
    executable(tools / "python3", '#!/bin/sh\ncase "$1" in -) exec "$CMA_FIXTURE_PYTHON" -;; *cma-desktop-browser) exec sleep 300;; *graphics-device.py|-c) exit 0;; *) exec "$CMA_FIXTURE_PYTHON" "$@";; esac\n')
    executable(tools / "labwc", """#!/bin/sh
touch "$CMA_FIXTURE_TMP/labwc-started"
exec "$CMA_FIXTURE_PYTHON" -c '
import os, socket, time
from pathlib import Path
address = Path(os.environ["XDG_RUNTIME_DIR"]) / "wayland-0"; address.unlink(missing_ok=True)
with socket.socket(socket.AF_UNIX) as listener: listener.bind(str(address)); listener.listen(); time.sleep(300)
'
""")
    executable(tools / "jq", '#!/bin/sh\ncase "$*" in *instance*) echo inst;; esac\n')
    executable(tools / "wayvnc", '#!/bin/sh\nwhile [ "$#" -gt 1 ]; do if [ "$1" = --unix-socket ]; then echo "$2" > "$CMA_FIXTURE_TMP/rfb-listener"; exec sleep 300; fi; shift; done\nexit 1\n')
    executable(tools / "vncviewer", '#!/bin/sh\nexec sleep 300\n')
    executable(tools / "websockify", '#!/bin/sh\nfor arg do case "$arg" in --unix-listen=*) echo "${arg#*=}" > "$CMA_FIXTURE_TMP/proxy-started";; esac; done\nexec sleep 300\n')
    return tools, home, local


def assert_tokyo_night_complete(home, *, custom_lock=False, linked_colors=False):
    state = home / ".local/state/omarchy/current"; theme = state / "theme"
    assert (state / "theme.name").read_text() == "tokyo-night\n" and os.readlink(state / "background") == "/usr/share/cma-desktop/wallpaper.png" and not (state / "next-theme").exists()
    assert (theme / "hyprland.lua").read_text() == 'active = "#7aa2f7"\ninactive = "rgba(595959aa)"\n'
    lock_body = b'text = "#aceace"\r\nborder = "#aceace"\r\n' if custom_lock else b'text = "#a9b1d6"\nborder = "#a9b1d6"\n'
    assert (theme / "shell.toml").read_bytes() == b'[bar]\nbackground = "#1a1b26"\nactive-border = "#7aa2f7"\n\n[lock]\n' + lock_body + b'[image-picker]\ntext = "#a9b1d6"\n'
    assert (theme / "foot.ini").read_bytes() == b"bg=1a1b26\r\nrgb=26,27,38\r\n" and (theme / "neovim.lua").read_text() == "-- static theme neovim\n"
    if not linked_colors: assert (theme / "colors.toml").stat().st_mode & 0o777 == 0o600
    assert (theme / "foot.ini").stat().st_mode & 0o777 == 0o600


def test_default_theme_cold_and_recovery(outer, inner):
    fail_modes = ("missing_colors_fail", "staging_palette_fail", "dangling_link_fail", "bg_link_fail", "bg_phys_dir_fail", "bg_owner_link_fail")
    modes = (
        "fresh", "stale_marker_only", "partial_theme_dir",
        "missing_single_file", "corrupt_single_byte", "missing_bg_link",
        "corrupt_marker_cr", "wrong_dir_mode", "custom_override_recovery",
        "parent_palette_symlink", *fail_modes,
    )
    for mode in modes:
        with tempfile.TemporaryDirectory(prefix=f"cma-omarchy-{mode}-") as temporary:
            root = Path(temporary)
            tools, home, local = setup_theme_harness(root, outer, inner)
            omarchy_root = root / "omarchy"
            write_synthetic_omarchy(omarchy_root, include_colors=(mode != "missing_colors_fail"))
            state = home / ".local/state/omarchy/current"
            def run_once(gen_name):
                generation = root / gen_name; generation.mkdir(mode=0o700); (generation / "token-ready").touch()
                for f in ("proxy-started", "labwc-started", "called-theme-set"): (local / f).unlink(missing_ok=True)
                env = dict(
                    os.environ, HOME=str(home), CMA_FIXTURE_OMARCHY=str(omarchy_root),
                    PATH=f'{tools}:{os.environ["PATH"]}', CMA_FIXTURE_BIN=str(tools),
                    CMA_FIXTURE_TMP=str(local), CMA_FIXTURE_PYTHON=sys.executable,
                    CMA_DESKTOP_GENERATION_DIR=str(generation),
                    CMA_DESKTOP_TOKEN_FILE=str(generation / "tok"), CMA_DESKTOP_TOKEN="0" * 32,
                )
                with (local / "launcher-output").open("wb") as log:
                    proc = subprocess.Popen([str(tools / "session")], env=env, stdout=log, stderr=log, start_new_session=True)
                    try:
                        if mode in fail_modes:
                            assert proc.wait(5) != 0
                            assert not (local / "labwc-started").exists() and not (generation / "omarchy-ready").exists()
                            assert not (state / "theme.name").exists()
                        else:
                            wait_for(local / "proxy-started", proc)
                            assert (generation / "omarchy-ready").is_file() and not (local / "called-theme-set").exists()
                            assert_tokyo_night_complete(home, custom_lock=(mode == "custom_override_recovery"), linked_colors=(mode in ("custom_override_recovery", "parent_palette_symlink")))
                    except Exception:
                        sys.stderr.write((local / "launcher-output").read_text()[-4000:])
                        if (local / "cma-omarchy.log").exists(): sys.stderr.write("\n--- cma-omarchy.log ---\n" + (local / "cma-omarchy.log").read_text()[-4000:])
                        raise
                    finally: stop(proc)
            if mode in ("missing_single_file", "corrupt_single_byte", "missing_bg_link", "corrupt_marker_cr", "wrong_dir_mode", "custom_override_recovery", "parent_palette_symlink"):
                if mode == "custom_override_recovery":
                    ov = home / ".config/omarchy/themes/tokyo-night"
                    (ov / "backgrounds").mkdir(parents=True); (ov / "icons.theme").write_text("custom-icons\n")
                    (ov / "backgrounds/.source-note").write_text("note\n"); os.symlink("0-wall.png", ov / "backgrounds/alias.png")
                    (ov / "neovim.lua").mkdir(); (ov / "stored-palettes").mkdir()
                    (ov / "stored-palettes/active.toml").write_bytes((omarchy_root / "themes/tokyo-night/colors.toml").read_bytes())
                    os.symlink("stored-palettes", ov / "palettes"); os.symlink("palettes/active.toml", ov / "colors.toml")
                    (ov / "user-lock.toml").write_bytes(b'text = "#aceace"\r\nborder = "#aceace"\r\n')
                    os.symlink("user-lock.toml", ov / "shell.lock.toml")
                elif mode == "parent_palette_symlink":
                    ov = home / ".config/omarchy/themes/tokyo-night"; ov.mkdir(parents=True); state.mkdir(parents=True)
                    (state / "shared-palette.toml").write_bytes((omarchy_root / "themes/tokyo-night/colors.toml").read_bytes())
                    os.symlink("../shared-palette.toml", ov / "colors.toml")
                run_once("gen-seed")
                if mode == "missing_single_file": (state / "theme/foot.ini").unlink()
                elif mode == "corrupt_single_byte":
                    fp = state / "theme/foot.ini"; st = fp.stat(); b = bytearray(fp.read_bytes()); b[0] ^= 1; fp.write_bytes(b)
                    os.utime(fp, ns=(st.st_atime_ns, st.st_mtime_ns))
                elif mode == "missing_bg_link": (state / "background").unlink()
                elif mode == "corrupt_marker_cr": (state / "theme.name").write_bytes(b"tokyo-night\r")
                elif mode == "wrong_dir_mode": (state / "theme/backgrounds").chmod(0o750)
                elif mode == "custom_override_recovery": (state / "theme/foot.ini").unlink(); (state / "background").unlink()
                elif mode == "parent_palette_symlink": (state / "theme/colors.toml").unlink()
            elif mode == "stale_marker_only": state.mkdir(parents=True); (state / "theme.name").write_text("broken-prev\n")
            elif mode == "staging_palette_fail":
                ov = home / ".config/omarchy/themes/tokyo-night"; ov.mkdir(parents=True)
                os.symlink("../next-theme/palette.toml", ov / "colors.toml")
                (state / "next-theme").mkdir(parents=True)
                (state / "next-theme/palette.toml").write_bytes((omarchy_root / "themes/tokyo-night/colors.toml").read_bytes())
                (state / "theme").mkdir(parents=True); os.symlink("../next-theme/palette.toml", state / "theme/colors.toml")
                (state / "theme.name").write_text("tokyo-night\n")
            elif mode == "dangling_link_fail":
                ov = home / ".config/omarchy/themes/tokyo-night"; ov.mkdir(parents=True)
                os.symlink("../theme/old-only.toml", ov / "foot.ini")
                (state / "theme").mkdir(parents=True); (state / "theme/old-only.toml").write_text("old\n")
                (state / "theme.name").write_text("tokyo-night\n")
            elif mode == "bg_link_fail":
                ov = home / ".config/omarchy/themes/tokyo-night"; ov.mkdir(parents=True)
                old_bg = root / "old-bg-dir"; old_bg.mkdir(); (old_bg / "foot.ini").write_text("old\n")
                state.mkdir(parents=True); os.symlink(str(old_bg), state / "background")
                os.symlink("../background/foot.ini", ov / "foot.ini")
            elif mode == "bg_phys_dir_fail":
                (state / "background").mkdir(parents=True); (state / "background/owner-palette.ini").write_text("keep-me\n")
                (state / "theme.name").write_text("tokyo-night\n")
            elif mode == "bg_owner_link_fail":
                state.mkdir(parents=True); os.symlink("/usr/share/cma-desktop/wallpaper.missing.png", state / "background")
                (state / "theme.name").write_text("tokyo-night\n")
            elif mode == "partial_theme_dir":
                (state / "theme").mkdir(parents=True); (state / "theme.name").write_text("tokyo-night\n")
                (state / "theme/colors.toml").write_text('background = "#000000"\n')
            run_once("gen-run")
            if mode == "custom_override_recovery":
                assert (state / "theme/icons.theme").read_text() == "custom-icons\n"
                assert (state / "theme/backgrounds/.source-note").read_text() == "note\n"
                assert os.readlink(state / "theme/backgrounds/alias.png") == "0-wall.png"
                assert (state / "theme/neovim.lua").is_file() and b'text = "#aceace"\r\n' in (state / "theme/shell.toml").read_bytes()
            elif mode == "parent_palette_symlink": assert os.readlink(state / "theme/colors.toml") == "../shared-palette.toml"
            elif mode == "staging_palette_fail": assert (state / "next-theme/palette.toml").is_file()
            elif mode == "dangling_link_fail": assert (state / "theme/old-only.toml").read_text() == "old\n"
            elif mode == "bg_phys_dir_fail": assert (state / "background/owner-palette.ini").read_text() == "keep-me\n"
            elif mode == "bg_owner_link_fail": assert os.readlink(state / "background") == "/usr/share/cma-desktop/wallpaper.missing.png"


def test_kill_after_cleanup_unmarked(inner):
    region = inner[inner.index("startup_event default_theme\n"):inner.index("\nchildren=()")]
    with tempfile.TemporaryDirectory(prefix="cma-omarchy-kill-cleanup-") as temporary:
        root = Path(temporary); home, omarchy_root = root / "home", root / "omarchy"
        write_synthetic_omarchy(omarchy_root)
        state, ov = home / ".local/state/omarchy/current", home / ".config/omarchy/themes/tokyo-night"
        ov.mkdir(parents=True); (state / "next-theme").mkdir(parents=True); (state / "theme").mkdir(parents=True)
        pal = (omarchy_root / "themes/tokyo-night/colors.toml").read_bytes()
        (state / "next-theme/colors.toml").write_bytes(pal); (state / "theme/colors.toml").write_bytes(pal)
        (state / "theme.name").write_text("tokyo-night\n")
        hook = root / "hook.py"
        hook.write_text(
            'import os, signal, sys\ncode = sys.stdin.read()\n'
            'def tr(f, e, a):\n'
            '    if f.f_code.co_name == "clean_staging_residue" and e == "return": os.killpg(os.getpgrp(), signal.SIGKILL)\n'
            '    return tr\n'
            'sys.settrace(tr); exec(compile(code, "<inner>", "exec"))\n'
        )
        shell = f'set -euo pipefail\nstartup_event() {{ :; }}\npython3() {{ {shlex.quote(sys.executable)} -B {shlex.quote(str(hook))}; }}\n' + region
        env = dict(os.environ, HOME=str(home), OMARCHY_PATH=str(omarchy_root), XDG_RUNTIME_DIR=str(root / "run"))
        res = subprocess.run(["/bin/bash", "-c", shell], env=env, capture_output=True, start_new_session=True, timeout=10)
        assert res.returncode == -signal.SIGKILL and not (state / "theme.name").exists() and not (state / "next-theme").exists()
        # Bridge link traversing next-theme to durable file outside staging must refuse before cleanup, clear theme.name, and preserve staging.
        shutil.rmtree(state); shutil.rmtree(ov); ov.mkdir(parents=True)
        (state / "next-theme").mkdir(parents=True); (state / "theme").mkdir(parents=True)
        (state / "durable-foot.ini").write_text("font=monospace\n")
        os.symlink("../durable-foot.ini", state / "next-theme/bridge.ini")
        (state / "theme/colors.toml").write_bytes(pal)
        (state / "theme/hyprland.lua").write_text("x\n"); (state / "theme/shell.toml").write_text("x\n")
        os.symlink("../next-theme/bridge.ini", ov / "foot.ini"); os.symlink("../next-theme/bridge.ini", state / "theme/foot.ini")
        (state / "theme.name").write_text("tokyo-night\n")
        res = subprocess.run(["/bin/bash", "-c", shell], env=env, capture_output=True, start_new_session=True, timeout=10)
        assert res.returncode == 1 and not (state / "theme.name").exists()
        assert os.readlink(state / "next-theme/bridge.ini") == "../durable-foot.ini"


OWNER_THEME_COLLISIONS = (
    ("owner_background_file", "state", "background", 1),
    ("owner_predecessor_file", "state", "theme/owner-palette.ini", 1),
    ("owner_staging_file", "state", "next-theme/owner-palette.ini", 1),
    ("owner_temporary_file", "state", ".background.tmp.owner", 1),
    ("owner_lock_file", "runtime", "omarchy-theme-set.lock", 0),
    ("owner_lock_link", "runtime", "omarchy-theme-set.lock", 0),
    ("owner_background_staging_referent", "state", "background", 1),
)


def theme_fixture_entries(root, case):
    assert stat.S_ISDIR(root.lstat().st_mode), (*case, root.name, "directory type")
    entries, pending = {}, [root]
    while pending:
        path = pending.pop()
        relative, mode, payload = path.relative_to(root).as_posix(), path.lstat().st_mode, None
        if stat.S_ISDIR(mode): pending.extend(path.iterdir())
        elif stat.S_ISLNK(mode): payload = os.readlink(path)
        elif stat.S_ISREG(mode): payload = path.read_bytes()
        entries[relative] = (stat.S_IFMT(mode), stat.S_IMODE(mode), payload)
    return entries


def owner_theme_expected(stock_theme):
    entries = {".": (stat.S_IFDIR, 0o700, None)}
    for path in stock_theme.rglob("*"):
        rel = path.relative_to(stock_theme).as_posix()
        entries[rel] = (stat.S_IFDIR, 0o700, None) if path.is_dir() else (stat.S_IFREG, 0o600, path.read_bytes())
    entries.update({
        "foot.ini": (stat.S_IFREG, 0o600, b"bg=1a1b26\r\nrgb=26,27,38\r\n"),
        "hyprland.lua": (stat.S_IFREG, 0o600, b'active = "#7aa2f7"\ninactive = "rgba(595959aa)"\n'),
        "shell.toml": (stat.S_IFREG, 0o600, b'[bar]\nbackground = "#1a1b26"\nactive-border = "#7aa2f7"\n\n[lock]\ntext = "#a9b1d6"\nborder = "#a9b1d6"\n[image-picker]\ntext = "#a9b1d6"\n'),
    })
    return entries


def assert_owner_theme_publication(state, expected, wallpaper, wallpaper_bytes, case):
    marker = state / "theme.name"
    assert os.path.lexists(marker), (*case, "marker missing")
    assert stat.S_ISREG(marker.lstat().st_mode), (*case, "marker type")
    assert stat.S_IMODE(marker.lstat().st_mode) == 0o600, (*case, "marker mode")
    assert marker.read_bytes() == b"tokyo-night\n", (*case, "marker bytes")
    background = state / "background"
    assert background.is_symlink(), (*case, "wallpaper type")
    assert os.readlink(background) == str(wallpaper), (*case, "wallpaper link")
    assert background.is_file(), (*case, "wallpaper unreadable")
    assert background.read_bytes() == wallpaper_bytes, (*case, "wallpaper bytes")
    observed = theme_fixture_entries(state / "theme", case)
    diffs = [p for p in sorted(expected.keys() | observed.keys()) if expected.get(p) != observed.get(p)]
    assert not diffs, (*case, "published entries differ", diffs)


def test_default_theme_preserves_owner_entry(inner, case):
    name, location, relative, expected_exit = case
    region = inner[inner.index("startup_event default_theme\n"):inner.index("\nchildren=()")]
    for orig, fix in (
        ('os.environ["HOME"]', 'os.environ["CMA_FIXTURE_THEME_HOME"]'),
        ('wallpaper_target = "/usr/share/cma-desktop/wallpaper.png"', 'wallpaper_target = os.environ["CMA_FIXTURE_THEME_WALLPAPER"]'),
    ):
        assert region.count(orig) == 1
        region = region.replace(orig, fix)
    with tempfile.TemporaryDirectory(prefix=f"cma-omarchy-{name}-") as temporary:
        root = Path(temporary); fixture_home, runtime, stock = root / "home", root / "runtime", root / "omarchy"
        state = fixture_home / ".local/state/omarchy/current"
        state.mkdir(parents=True, mode=0o700); runtime.mkdir(mode=0o700); write_synthetic_omarchy(stock)
        stock_theme = stock / "themes/tokyo-night"; wallpaper = root / "wallpaper.png"
        wallpaper_bytes = b"synthetic CMA wallpaper\n"; wallpaper.write_bytes(wallpaper_bytes)
        owner = {"state": state, "runtime": runtime}[location] / relative
        owner.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
        referent = None
        if name in ("owner_background_staging_referent", "owner_lock_link"):
            if name == "owner_lock_link":
                link_target, referent_bytes, referent_permissions = "owner-lock-data", b"owner lock data\n", 0o640
            else:
                image = Path("backgrounds/0-winding-road.jpg")
                link_target, referent_bytes, referent_permissions = (Path("next-theme") / image).as_posix(), b"synthetic stock and owner wallpaper\n", 0o600
                (stock_theme / image).write_bytes(referent_bytes)
            referent = owner.parent / link_target
            referent.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
            referent.write_bytes(referent_bytes); referent.chmod(referent_permissions)
            referent_mode = referent.lstat().st_mode
            owner.symlink_to(link_target)
        else:
            owner_bytes = b"owner data at " + name.encode("ascii") + b"\n"
            owner.write_bytes(owner_bytes); owner.chmod(0o640)
        owner_mode, marker = owner.lstat().st_mode, state / "theme.name"
        if expected_exit == 0: expected = owner_theme_expected(stock_theme)
        else:
            (runtime / "omarchy-theme-set.lock").touch(mode=0o600); marker.write_bytes(b"tokyo-night\n")
            marker_relative = marker.relative_to(fixture_home).as_posix()
            documents = fixture_home / "Documents"; documents.mkdir()
            (documents / "theme.name").write_bytes(b"owner document\n")
            (documents / "palette").symlink_to("theme.name")
        shell = f'set -euo pipefail\numask 077\nstartup_event() {{ :; }}\npython3() {{ {shlex.quote(sys.executable)} -B "$@"; }}\n' + region
        env = dict(os.environ, CMA_FIXTURE_THEME_HOME=str(fixture_home), CMA_FIXTURE_THEME_WALLPAPER=str(wallpaper), OMARCHY_PATH=str(stock), XDG_RUNTIME_DIR=str(runtime))
        for attempt in (1, 2):
            attempt_case = (name, attempt)
            if expected_exit == 1:
                home_before, runtime_before = theme_fixture_entries(fixture_home, attempt_case), theme_fixture_entries(runtime, attempt_case)
                if attempt == 1:
                    assert marker_relative in home_before, (*attempt_case, "stale marker missing")
                    del home_before[marker_relative]
                else:
                    assert marker_relative not in home_before, (*attempt_case, "restart marker present")
            res = subprocess.run(["/bin/bash", "-c", shell], env=env, capture_output=True, text=True, timeout=10)
            assert res.returncode == expected_exit, (name, attempt, "unexpected exit", res.returncode, expected_exit, res.stderr)
            assert owner.parent.is_dir() and not owner.parent.is_symlink(), (name, attempt, "owner parent replaced")
            assert os.path.lexists(owner), (name, attempt, "owner entry removed")
            assert owner.lstat().st_mode == owner_mode, (name, attempt, "owner type or mode changed")
            if referent is None: assert owner.read_bytes() == owner_bytes, (name, attempt, "owner bytes changed")
            else:
                assert os.readlink(owner) == link_target, (name, attempt, "owner link changed")
                assert os.path.lexists(referent), (name, attempt, "owner referent removed")
                assert referent.lstat().st_mode == referent_mode, (name, attempt, "referent type or mode changed")
                assert referent.read_bytes() == referent_bytes, (name, attempt, "referent bytes changed")
                assert owner.read_bytes() == referent_bytes, (name, attempt, "owner link stopped resolving")
            if expected_exit == 0: assert_owner_theme_publication(state, expected, wallpaper, wallpaper_bytes, attempt_case)
            else:
                assert not os.path.lexists(marker), (*attempt_case, "refusal left a marker")
                home_after = theme_fixture_entries(fixture_home, attempt_case)
                diffs = [p for p in sorted(home_before.keys() | home_after.keys()) if home_before.get(p) != home_after.get(p)]
                assert not diffs, (*attempt_case, "refusal changed Home", diffs)
                assert theme_fixture_entries(runtime, attempt_case) == runtime_before, (*attempt_case, "refusal changed runtime")


def test_owner_recovery(inner):
    test_kill_after_cleanup_unmarked(inner)
    for owner_case in OWNER_THEME_COLLISIONS:
        test_default_theme_preserves_owner_entry(inner, owner_case)
