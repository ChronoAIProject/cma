

def theme_io_fixture(root, inner):
    region = inner[inner.index("startup_event default_theme\n"):inner.index("\nchildren=()")]
    region = region.replace('wallpaper_target = "/usr/share/cma-desktop/wallpaper.png"', 'wallpaper_target = os.environ["CMA_FIXTURE_THEME_WALLPAPER"]')
    home, runtime, stock = root / "home", root / "runtime", root / "omarchy"
    home.mkdir()
    runtime.mkdir(mode=0o700)
    write_synthetic_omarchy(stock)
    wallpaper = root / "wallpaper.png"
    wallpaper.write_bytes(b"synthetic wallpaper\n")
    env = dict(os.environ, HOME=str(home), OMARCHY_PATH=str(stock), XDG_RUNTIME_DIR=str(runtime), CMA_FIXTURE_THEME_WALLPAPER=str(wallpaper))
    hook = root / "fault.py"
    shell = f'set -euo pipefail\numask 077\nstartup_event() {{ :; }}\npython3() {{ {shlex.quote(sys.executable)} -B {shlex.quote(str(hook))}; }}\n' + region

    def run(fault=""):
        hook.write_text("import sys\n" + fault + "\nexec(compile(sys.stdin.read(), '<theme>', 'exec'))\n")
        return subprocess.run(["/bin/bash", "-c", shell], env=env, capture_output=True, text=True, timeout=10)

    expected = owner_theme_expected(stock / "themes/tokyo-night")
    return run, home, runtime, home / ".local/state/omarchy/current", expected, wallpaper


def theme_snapshot(home, runtime, state, case, *, remove_marker=False):
    home_entries = theme_fixture_entries(home, case)
    if remove_marker:
        del home_entries[(state / "theme.name").relative_to(home).as_posix()]
    return home_entries, theme_fixture_entries(runtime, case), (state / "theme").stat().st_ino


def path_fault(method, target, phase):
    return f"""
import errno, inspect
from pathlib import Path

method, target, phase = {method!r}, Path({str(target)!r}), {phase!r}
original = getattr(Path, method)

def inject(path, *args, **kwargs):
    if path == target and any(frame.function == phase for frame in inspect.stack()):
        print(f"injected {{method}} EIO in {{phase}}", file=sys.stderr)
        raise OSError(errno.EIO, "fixture path I/O failure", str(path))
    return original(path, *args, **kwargs)

setattr(Path, method, inject)
"""


def test_verified_theme_cleanup_io_failure(inner):
    for fault in ("remove", "ownership lookup", "cleanup lookup", "absence readback"):
        with tempfile.TemporaryDirectory(prefix="cma-theme-cleanup-io-") as temporary:
            run, home, runtime, state, expected, wallpaper = theme_io_fixture(Path(temporary), inner)
            assert run().returncode == 0
            staging = state / "next-theme"
            staging.mkdir(mode=0o700)
            (staging / "colors.toml").write_bytes((state / "theme/colors.toml").read_bytes())
            owner = home / "owner.txt"
            owner.write_bytes(b"owner data\n")
            baseline = theme_snapshot(home, runtime, state, (fault,), remove_marker=True)
            if fault == "ownership lookup":
                injection = path_fault("stat", staging, "is_managed_tree")
            elif fault == "cleanup lookup":
                injection = path_fault("stat", staging, "clean_staging_residue")
            else:
                injection = f"""
import errno, inspect, shutil
from pathlib import Path

remove, read_stat = shutil.rmtree, Path.stat
cleanup_returned = False
target = Path({str(staging)!r})

def remove_staging(path, *args, **kwargs):
    global cleanup_returned
    if path == target:
        cleanup_returned = True
        if {fault!r} == "absence readback":
            return
        print("injected cleanup EIO", file=sys.stderr)
        if kwargs.get("ignore_errors", False):
            return
        raise OSError(errno.EIO, "fixture cleanup failure", str(path))
    return remove(path, *args, **kwargs)

def read_staging(path, *args, **kwargs):
    if path == target and cleanup_returned and {fault!r} == "absence readback":
        print("injected absence readback EIO", file=sys.stderr)
        raise OSError(errno.EIO, "fixture absence readback failure", str(path))
    return read_stat(path, *args, **kwargs)

shutil.rmtree, Path.stat = remove_staging, read_staging
"""
            result = run(injection)
            assert result.returncode == 1 and "injected " in result.stderr, (fault, result)
            assert theme_snapshot(home, runtime, state, (fault, "refused")) == baseline
            assert staging.is_dir()
            assert run().returncode == 0
            assert_owner_theme_publication(state, expected, wallpaper, wallpaper.read_bytes(), (fault, "restart"))
            assert not staging.exists() and owner.read_bytes() == b"owner data\n"


test_verified_theme_cleanup_io_failure(sys.argv[2])


def walk_fault(phase, directory, fault):
    return f"""
from contextlib import contextmanager
import errno, inspect, os
from pathlib import Path

scan = os.scandir
phase, target, fault = {phase!r}, Path({str(directory)!r}), {fault!r}

def raise_failure(frame):
    marker = "marked" if frame.f_globals["marker_path"].exists() else "unmarked"
    print(f"injected {{fault}} EIO in {{phase}} ({{marker}})", file=sys.stderr)
    raise OSError(errno.EIO, "fixture traversal failure", str(target))

class UnreadableEntry:
    def __init__(self, entry, frame):
        self.entry, self.frame = entry, frame

    def __getattr__(self, name):
        return getattr(self.entry, name)

    def stat(self, **kwargs):
        raise_failure(self.frame)

    def is_dir(self, **kwargs):
        raise_failure(self.frame)

@contextmanager
def unreadable_entries(path, frame):
    with scan(path) as entries:
        yield (UnreadableEntry(entry, frame) if entry.name == target.name else entry for entry in entries)

def inject(path):
    relevant = isinstance(path, (str, Path)) and Path(path) in (target, target.parent)
    frame = next((r.frame for r in inspect.stack() if r.function == phase), None) if relevant else None
    if frame is not None and fault == "listing" and Path(path) == target:
        raise_failure(frame)
    if frame is not None and fault == "classification" and Path(path) == target.parent:
        return unreadable_entries(path, frame)
    # Other callers, including shutil.rmtree, can iterate a scan directly.
    return scan(path)

os.scandir = inject
"""


def test_theme_walk_io_failure(inner):
    for fault in ("listing", "classification"):
        for phase in ("is_managed_tree", "is_exact_tokyo_night", "published_valid"):
            with tempfile.TemporaryDirectory(prefix="cma-theme-walk-io-") as temporary:
                run, home, runtime, state, expected, wallpaper = theme_io_fixture(Path(temporary), inner)
                overlay = home / ".config/omarchy/themes/tokyo-night/backgrounds"
                overlay.mkdir(parents=True)
                owner = overlay / "owner.txt"
                payload = b"owner overlay\n"
                owner.write_bytes(payload)
                expected["backgrounds/owner.txt"] = (stat.S_IFREG, 0o600, payload)
                assert run().returncode == 0
                assert_owner_theme_publication(state, expected, wallpaper, wallpaper.read_bytes(), (phase, fault, "seed"))
                before = theme_snapshot(home, runtime, state, (phase, fault), remove_marker=True)
                for attempt in (1, 2):
                    reached = "published_valid" if phase == "is_exact_tokyo_night" and attempt == 2 else phase
                    result = run(walk_fault(reached, state / "theme/backgrounds", fault))
                    marker_state = "marked" if attempt == 1 else "unmarked"
                    assert result.returncode == 1 and f"injected {fault} EIO in {reached} ({marker_state})" in result.stderr, result
                    after = theme_snapshot(home, runtime, state, (phase, fault, attempt))
                    if reached == "published_valid" and attempt == 2:
                        # With the marker gone the installer reaches the post-repair
                        # link walk. It must withhold the new completion marker.
                        assert after[:2] == before[:2], (phase, fault, attempt)
                    else:
                        assert after == before, (phase, fault, attempt)
                assert run().returncode == 0
                assert_owner_theme_publication(state, expected, wallpaper, wallpaper.read_bytes(), (phase, fault, "restart"))
                assert owner.read_bytes() == payload


def test_staging_classification_preserves_unmanaged_owner_entry(inner):
    with tempfile.TemporaryDirectory(prefix="cma-theme-staging-classify-") as temporary:
        run, home, runtime, state, expected, wallpaper = theme_io_fixture(Path(temporary), inner)
        assert run().returncode == 0
        buried = state / "next-theme/backgrounds/owner.txt"
        buried.parent.mkdir(parents=True, mode=0o700)
        buried.write_bytes(b"unmanaged owner data\n")
        before = theme_snapshot(home, runtime, state, ("staging classification",), remove_marker=True)
        for attempt in (1, 2):
            result = run(walk_fault("is_managed_tree", buried.parent, "classification"))
            assert result.returncode == 1 and "injected classification EIO in is_managed_tree" in result.stderr, result
            assert theme_snapshot(home, runtime, state, ("staging classification", attempt)) == before
        result = run()
        assert result.returncode == 1 and "refusing to overwrite unmanaged owner state" in result.stderr, result
        assert theme_snapshot(home, runtime, state, ("ordinary staging refusal",)) == before
        buried.rename(home / "owner.txt")
        assert run().returncode == 0
        assert_owner_theme_publication(state, expected, wallpaper, wallpaper.read_bytes(), ("staging classification", "restart"))
        assert (home / "owner.txt").read_bytes() == b"unmanaged owner data\n"


def test_preflight_io_error_cannot_trigger_default_repair(inner):
    for method, phase, relative in (
        ("read_bytes", "is_exact_tokyo_night", "theme/foot.ini"),
        ("stat", "published_valid", "theme/colors.toml"),
        ("read_bytes", "is_non_default_user_theme", "theme.name"),
        ("iterdir", "is_non_default_user_theme", "theme"),
        ("read_bytes", "read_ext", "../../../owner-overrides/lock.toml"),
    ):
        with tempfile.TemporaryDirectory(prefix="cma-theme-preflight-io-") as temporary:
            run, home, runtime, state, expected, wallpaper = theme_io_fixture(Path(temporary), inner)
            assert run().returncode == 0
            marker = state / "theme.name"
            owner_theme = phase == "is_non_default_user_theme"
            if owner_theme:
                marker.write_bytes(b"owner-theme\n")
            target = state / relative
            if phase == "read_ext":
                target = home / "owner-overrides/lock.toml"
                target.parent.mkdir()
                target.write_bytes(b'text = "#987654"\n')
                overlay = home / ".config/omarchy/themes/tokyo-night"
                overlay.mkdir(parents=True)
                (overlay / "shell.lock.toml").symlink_to(target)
            before = theme_snapshot(home, runtime, state, (phase, method), remove_marker=not owner_theme)
            result = run(path_fault(method, target, phase))
            assert result.returncode == 1 and f"injected {method} EIO in {phase}" in result.stderr, result
            assert theme_snapshot(home, runtime, state, (phase, method, "refused")) == before
            assert run().returncode == 0
            if owner_theme:
                assert marker.read_bytes() == b"owner-theme\n"
                assert theme_snapshot(home, runtime, state, (phase, method, "restart")) == before
            elif phase == "read_ext":
                assert b'text = "#987654"\n' in (state / "theme/shell.toml").read_bytes()
                assert (state / "theme/shell.lock.toml").resolve() == target.resolve()
                assert marker.read_bytes() == b"tokyo-night\n"
            else:
                assert_owner_theme_publication(state, expected, wallpaper, wallpaper.read_bytes(), (phase, method, "restart"))


test_theme_walk_io_failure(sys.argv[2])
test_staging_classification_preserves_unmanaged_owner_entry(sys.argv[2])
test_preflight_io_error_cannot_trigger_default_repair(sys.argv[2])


def lookup_fault(target):
    return f"""
import errno, inspect, os
from pathlib import Path

target = Path({str(target)!r})

def fail_lookup(operation):
    def inject(path, *args, **kwargs):
        if isinstance(path, (str, Path)) and Path(path) == target:
            if any(frame.function == "bg_managed_or_absent" for frame in inspect.stack()):
                print("injected background lookup EIO", file=sys.stderr)
                raise OSError(errno.EIO, "fixture background lookup failure", str(path))
        return operation(path, *args, **kwargs)
    return inject

os.stat = fail_lookup(os.stat)
os.lstat = fail_lookup(os.lstat)
"""


def template_listing_fault(directory):
    return f"""
import errno, os
from pathlib import Path

directory = Path({str(directory)!r})

def fail_listing(list_entries):
    def inject(path, *args, **kwargs):
        if isinstance(path, (str, Path)) and Path(path) == directory:
            print("injected owner template listing EIO", file=sys.stderr)
            raise OSError(errno.EIO, "fixture template listing failure", str(path))
        return list_entries(path, *args, **kwargs)
    return inject

os.listdir = fail_listing(os.listdir)
os.scandir = fail_listing(os.scandir)
"""


def test_unknown_background_ownership_preserves_owner_file(inner):
    with tempfile.TemporaryDirectory(prefix="cma-theme-background-io-") as temporary:
        run, home, runtime, state, expected, wallpaper = theme_io_fixture(Path(temporary), inner)
        assert run().returncode == 0
        background = state / "background"
        background.unlink()
        background.write_bytes(b"owner wallpaper\n")
        inode = background.lstat().st_ino
        before = theme_snapshot(home, runtime, state, ("background lookup",), remove_marker=True)
        for attempt in (1, 2):
            result = run(lookup_fault(background))
            assert result.returncode == 1 and "injected background lookup EIO" in result.stderr, result
            assert theme_snapshot(home, runtime, state, ("background lookup", attempt)) == before
            assert background.lstat().st_ino == inode
        result = run()
        assert result.returncode == 1 and "refusing to overwrite unmanaged owner state" in result.stderr, result
        assert theme_snapshot(home, runtime, state, ("background lookup", "fault-free refusal")) == before
        assert background.lstat().st_ino == inode
        background.rename(home / "owner-wallpaper")
        assert run().returncode == 0
        assert_owner_theme_publication(state, expected, wallpaper, wallpaper.read_bytes(), ("background lookup", "restart"))
        assert (home / "owner-wallpaper").lstat().st_ino == inode
        assert (home / "owner-wallpaper").read_bytes() == b"owner wallpaper\n"


def test_unreadable_owner_template_cannot_publish_stock(inner):
    with tempfile.TemporaryDirectory(prefix="cma-theme-template-io-") as temporary:
        run, home, runtime, state, expected, wallpaper = theme_io_fixture(Path(temporary), inner)
        assert run().returncode == 0
        templates = home / ".config/omarchy/themed"
        templates.mkdir(parents=True)
        body = b"owner-palette={{ foreground }}\r\n"
        (templates / "foot.ini.tpl").write_bytes(body)
        before = theme_snapshot(home, runtime, state, ("owner template listing",), remove_marker=True)
        for attempt in (1, 2):
            result = run(template_listing_fault(templates))
            assert result.returncode == 1 and "injected owner template listing EIO" in result.stderr, result
            assert theme_snapshot(home, runtime, state, ("owner template listing", attempt)) == before
        expected["foot.ini"] = (stat.S_IFREG, 0o600, b"owner-palette=#a9b1d6\r\n")
        assert run().returncode == 0
        assert_owner_theme_publication(state, expected, wallpaper, wallpaper.read_bytes(), ("owner template listing", "restart"))
        assert (templates / "foot.ini.tpl").read_bytes() == body


test_unknown_background_ownership_preserves_owner_file(sys.argv[2])
test_unreadable_owner_template_cannot_publish_stock(sys.argv[2])


def test_invalid_owner_directory_refuses_publication(inner):
    for relative in (
        ".config/omarchy/themes/tokyo-night",
        ".config/omarchy/themed",
        ".config/omarchy/themes",
        ".config/omarchy",
        ".config",
    ):
        for kind in ("file", "dangling link"):
            with tempfile.TemporaryDirectory(prefix="cma-theme-owner-directory-") as temporary:
                run, home, runtime, state, expected, wallpaper = theme_io_fixture(Path(temporary), inner)
                assert run().returncode == 0
                path = home / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                if kind == "file":
                    path.write_bytes(b"owner data")
                else:
                    path.symlink_to("missing")
                case = (relative, kind)
                before = theme_snapshot(home, runtime, state, case, remove_marker=True)
                result = run()
                assert result.returncode == 1 and str(path) in result.stderr, (case, result)
                assert theme_snapshot(home, runtime, state, case) == before
                path.unlink()
                assert run().returncode == 0
                assert_owner_theme_publication(state, expected, wallpaper, wallpaper.read_bytes(), case)


def test_owner_directory_links_resolve_before_publishing(inner):
    with tempfile.TemporaryDirectory(prefix="cma-theme-owner-directory-link-") as temporary:
        root = Path(temporary)
        run, home, runtime, state, expected, wallpaper = theme_io_fixture(root, inner)
        owner = root / "owner-config"
        templates = owner / "themed"
        templates.mkdir(parents=True)
        (templates / "foot.ini.tpl").write_bytes(b"owner-palette={{ foreground }}\n")
        config = home / ".config"
        config.mkdir()
        (config / "omarchy").symlink_to(owner, target_is_directory=True)
        expected["foot.ini"] = (stat.S_IFREG, 0o600, b"owner-palette=#a9b1d6\n")
        result = run()
        assert result.returncode == 0, result.stderr
        assert_owner_theme_publication(state, expected, wallpaper, wallpaper.read_bytes(), ("owner directory link",))


test_invalid_owner_directory_refuses_publication(sys.argv[2])
test_owner_directory_links_resolve_before_publishing(sys.argv[2])


def owner_temp_census_fault(directory):
    return f"""
import errno, inspect
from pathlib import Path

directory = Path({str(directory)!r})
iterdir, is_dir = Path.iterdir, Path.is_dir

def affected(path):
    return path == directory and any(frame.function == "all_temps_managed" for frame in inspect.stack())

def skip_on_probe(path):
    if affected(path):
        # Python 3.14 predicates can translate EIO to a false result.
        print("injected suppressed state directory probe EIO", file=sys.stderr)
        return False
    return is_dir(path)

def refuse_listing(path):
    if affected(path):
        print("injected owner-temp census EIO", file=sys.stderr)
        raise OSError(errno.EIO, "fixture state directory listing failed", str(path))
    return iterdir(path)

Path.is_dir, Path.iterdir = skip_on_probe, refuse_listing
"""


def test_unknown_owner_temp_census_refuses_fast_start(inner):
    with tempfile.TemporaryDirectory(prefix="cma-theme-temp-census-") as temporary:
        run, home, runtime, state, expected, wallpaper = theme_io_fixture(Path(temporary), inner)
        assert run().returncode == 0
        owner_temp = state / ".background.tmp.owner"
        owner_temp.write_bytes(b"owner entry at a reserved-looking name\n")
        inode = owner_temp.stat().st_ino
        before = theme_snapshot(home, runtime, state, ("owner-temp census",), remove_marker=True)
        for attempt in (1, 2):
            result = run(owner_temp_census_fault(state))
            assert result.returncode == 1 and "injected owner-temp census EIO" in result.stderr, result
            assert theme_snapshot(home, runtime, state, ("owner-temp census", attempt)) == before
            assert owner_temp.stat().st_ino == inode
        result = run()
        assert result.returncode == 1 and "refusing to overwrite unmanaged owner state" in result.stderr, result
        assert theme_snapshot(home, runtime, state, ("owner-temp census", "fault-free refusal")) == before
        moved = home / "owner-entry"
        owner_temp.rename(moved)
        assert run().returncode == 0
        assert_owner_theme_publication(state, expected, wallpaper, wallpaper.read_bytes(), ("owner-temp census", "restart"))
        assert moved.stat().st_ino == inode and moved.read_bytes() == b"owner entry at a reserved-looking name\n"


def marker_withdrawal_fault(state, *, fail_unlink):
    return f"""
import errno, os, shutil
from pathlib import Path

state = Path({str(state)!r})
marker, staging = state / "theme.name", state / "next-theme"
exists, unlink, rmtree = Path.exists, Path.unlink, shutil.rmtree

def suppress_marker_probe(path, *args, **kwargs):
    if path == marker:
        return False
    return exists(path, *args, **kwargs)

def withdraw_marker(path, *args, **kwargs):
    if path == marker and {fail_unlink!r}:
        print("injected marker unlink EIO", file=sys.stderr)
        raise OSError(errno.EIO, "fixture marker withdrawal failed", str(path))
    return unlink(path, *args, **kwargs)

def interrupt_before_first_remove(path, *args, **kwargs):
    if Path(path) == staging:
        print(f"first destructive step sees marker {{'present' if os.path.lexists(marker) else 'absent'}}", file=sys.stderr)
        raise OSError(errno.EIO, "fixture interrupted before staging removal", str(path))
    return rmtree(path, *args, **kwargs)

Path.exists, Path.unlink, shutil.rmtree = suppress_marker_probe, withdraw_marker, interrupt_before_first_remove
"""


def test_repair_withdraws_marker_before_destructive_work(inner):
    for fail_unlink in (False, True):
        with tempfile.TemporaryDirectory(prefix="cma-theme-marker-withdrawal-") as temporary:
            run, home, runtime, state, expected, wallpaper = theme_io_fixture(Path(temporary), inner)
            assert run().returncode == 0
            (state / "theme/foot.ini").unlink()
            staging = state / "next-theme"
            staging.mkdir(mode=0o700)
            (staging / "colors.toml").write_bytes((state / "theme/colors.toml").read_bytes())
            case = ("marker withdrawal", fail_unlink)
            before = theme_snapshot(home, runtime, state, case, remove_marker=not fail_unlink)
            for attempt in (1, 2):
                result = run(marker_withdrawal_fault(state, fail_unlink=fail_unlink))
                assert result.returncode == 1, (case, attempt, result)
                if fail_unlink:
                    assert "injected marker unlink EIO" in result.stderr, result
                    assert "first destructive step" not in result.stderr, result
                else:
                    assert "first destructive step sees marker absent" in result.stderr, result
                    assert "first destructive step sees marker present" not in result.stderr, result
                assert theme_snapshot(home, runtime, state, (*case, attempt)) == before
            assert run().returncode == 0
            assert_owner_theme_publication(state, expected, wallpaper, wallpaper.read_bytes(), case)


test_unknown_owner_temp_census_refuses_fast_start(sys.argv[2])
test_repair_withdraws_marker_before_destructive_work(sys.argv[2])
