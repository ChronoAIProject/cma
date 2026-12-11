#!/bin/bash
set -euo pipefail
desktop_ready_file=$1 rfb_socket=$2
{ : >&3; } 2>/dev/null || exec 3>&2
startup_started_us=${EPOCHREALTIME/./}
startup_stage=environment
startup_event() {
  startup_stage=$1
  printf 'omarchy desktop startup phase=%s elapsed_ms=%s\n' "$startup_stage" \
    "$(( (${EPOCHREALTIME/./} - startup_started_us) / 1000 ))" >&3
}
export OMARCHY_PATH=${OMARCHY_PATH:-/usr/share/omarchy}
export PATH=/home/cma/.local/bin:/usr/local/bin:/usr/share/omarchy/bin:/usr/bin
export XDG_CURRENT_DESKTOP=Hyprland XDG_SESSION_TYPE=wayland LANG=en_US.UTF-8 XCURSOR_SIZE=24
export QT_QPA_PLATFORM=wayland QT_QUICK_BACKEND=software QSG_RHI_BACKEND=software
mkdir -p "$HOME/.config" "$HOME/.local/state/omarchy" "$HOME/.local/share/applications"
if [[ ! -e "$HOME/.config/omarchy/shell.json" ]]; then
  cp -an "$OMARCHY_PATH/config/." "$HOME/.config/"
  printf 'foot.desktop\n' > "$HOME/.config/xdg-terminals.list"
  printf '[Default Applications]\nx-scheme-handler/http=chromium.desktop\nx-scheme-handler/https=chromium.desktop\ntext/html=chromium.desktop\n' > "$HOME/.config/mimeapps.list"
  python3 - <<'PY'
import json, os
from pathlib import Path
p = Path(os.environ['HOME']) / '.config/omarchy/shell.json'
d = json.loads(p.read_text()); d['idle'] = {'screensaver': 0, 'lock': 0}
p.write_text(json.dumps(d))
PY
fi
startup_event default_theme
if python3 - <<'PY'
from __future__ import annotations
import fcntl, os, re, shutil, stat
from pathlib import Path
home = Path(os.environ["HOME"])
omarchy_path = Path(os.environ.get("OMARCHY_PATH", "/usr/share/omarchy"))
state_dir = home / ".local/state/omarchy/current"
current_dir, next_dir = state_dir / "theme", state_dir / "next-theme"
marker_path, bg_path = state_dir / "theme.name", state_dir / "background"
wallpaper_target = "/usr/share/cma-desktop/wallpaper.png"
source_dir, templates_dir = omarchy_path / "themes/tokyo-night", omarchy_path / "default/themed"
user_theme_dir, user_templates_dir = home / ".config/omarchy/themes/tokyo-night", home / ".config/omarchy/themed"
lock_path = Path(os.environ.get("XDG_RUNTIME_DIR") or "/tmp") / "omarchy-theme-set.lock"
DENIED_REPO_FILES = {"alacritty.toml", "foot.ini", "ghostty.conf", "kitty.conf", "vscode.json"}
KEY_RE, VAL_RE = re.compile(r"^[A-Za-z0-9_-]+$"), re.compile(r"^[A-Za-z0-9#(),._+/% -]*$")
HEX6_RE, HEX68_RE = re.compile(r"^#[0-9A-Fa-f]{6}$"), re.compile(r"^#([0-9A-Fa-f]{6})(?:[0-9A-Fa-f]{2})?$")
RGB_HEX_RE = re.compile(r"^[Rr][Gg][Bb][Aa]?\(([0-9A-Fa-f]{6})(?:[0-9A-Fa-f]{2})?\)$")
RGB_DEC_RE = re.compile(r"^[Rr][Gg][Bb][Aa]?\((\d+),(\d+),(\d+)(?:,[0-9.]+)?\)$")
HEX0X_RE, ANGLE_RE = re.compile(r"^0x[0-9A-Fa-f]{2}([0-9A-Fa-f]{6})$"), re.compile(r"^-?[0-9]+(?:\.[0-9]+)?deg$")
MIX_RE = re.compile(r"\{\{[ \t]*mix(_strip|_rgb)?[ \t]+[A-Za-z0-9_]+[ \t]+[A-Za-z0-9_]+[ \t]+[0-9]+(?:\.[0-9]+)?%?[ \t]*\}\}")
GRAD_RE = re.compile(r"\{\{[ \t]*(?:hypr_gradient|gradient_start|shell_gradient)[ \t]+[^}]+[ \t]*\}\}")
SECTION_RE, SECTION_NAME_RE = re.compile(r"^[ \t]*\[([^\]]+)\][ \t]*(?:$|#)"), re.compile(r"^[A-Za-z0-9_-]+$")
def hex_to_rgb(v: str) -> str:
    h = v.lstrip("#"); return f"{int(h[0:2],16)},{int(h[2:4],16)},{int(h[4:6],16)}"
def mix_color(start: str, end: str, amount_raw: str) -> str:
    s, e = start.lstrip("#"), end.lstrip("#")
    amt = float(amount_raw[:-1]) / 100.0 if amount_raw.endswith("%") else float(amount_raw)
    amt = max(0.0, min(1.0, amt / 100.0 if not amount_raw.endswith("%") and amt > 1.0 else amt))
    sr, sg, sb, er, eg, eb = int(s[0:2], 16), int(s[2:4], 16), int(s[4:6], 16), int(e[0:2], 16), int(e[2:4], 16), int(e[4:6], 16)
    return f"#{int(sr*(1-amt)+er*amt+0.5):02x}{int(sg*(1-amt)+eg*amt+0.5):02x}{int(sb*(1-amt)+eb*amt+0.5):02x}"
def parse_and_resolve_colors(colors_bytes: bytes, has_light_mode: bool) -> dict[str, str]:
    c: dict[str, str] = {}
    for line in colors_bytes.decode("utf-8").splitlines():
        if "=" not in line: continue
        raw_k, raw_v = line.split("=", 1); key = raw_k.replace('"', "").replace("'", "").replace(" ", "")
        if not key or key.startswith("#"): continue
        m = re.search(r'["\']([^"\']*)["\']', raw_v); val = m.group(1) if m else raw_v.strip()
        if KEY_RE.match(key) and VAL_RE.match(val): c[key] = val
    def alias(dst: str, src: str) -> None:
        if not c.get(dst): c[dst] = c.get(src, "")
    legacy = {"background": "bg", "dark_background": "dark_bg", "darker_background": "darker_bg", "lighter_background": "lighter_bg", "foreground": "fg", "dark_foreground": "dark_fg", "light_foreground": "light_fg", "bright_foreground": "bright_fg"}
    for k, v in legacy.items(): alias(k, v)
    alias("background", "color0"); alias("foreground", "color7")
    if c.get("background"): c["color0"] = c["background"]
    if c.get("foreground"): c["color7"] = c["foreground"]
    for dst, src in (("red","color1"),("green","color2"),("yellow","color3"),("blue","color4"),("magenta","color5"),("cyan","color6"),("bright_red","color9"),("bright_green","color10"),("bright_yellow","color11"),("bright_blue","color12"),("bright_magenta","color13"),("bright_cyan","color14"),("magenta","purple"),("bright_magenta","bright_purple")): alias(dst, src)
    c["light_foreground"], c["bright_foreground"] = c.get("light_foreground") or c.get("color7") or c.get("foreground", ""), c.get("bright_foreground") or c.get("color15") or c.get("foreground", "")
    c["cursor"], c["lighter_background"] = c["bright_foreground"], c.get("lighter_background") or c.get("color0") or c.get("background", "")
    c["dark_foreground"] = c.get("dark_foreground") or c.get("color8") or c.get("foreground", "")
    c["muted"], c["selection"] = c.get("muted") or c.get("color8") or c.get("dark_foreground", ""), c.get("selection") or c.get("selection_background") or c.get("color8") or c.get("color0") or c.get("background", "")
    c["selection_background"], c["selection_foreground"] = c.get("selection_background") or c["selection"], c.get("selection_foreground") or c["bright_foreground"]
    c["orange"] = c.get("orange") or c.get("yellow", "")
    if not c.get("brown"): c["brown"] = mix_color(c["orange"], "#000000", "50%")
    for dst, base, target, pct in (("dark_background","background","#000000","25%"),("darker_background","background","#000000","50%"),("bright_red","red","#ffffff","20%"),("bright_yellow","yellow","#ffffff","20%"),("bright_green","green","#ffffff","20%"),("bright_cyan","cyan","#ffffff","20%"),("bright_blue","blue","#ffffff","20%"),("bright_magenta","magenta","#ffffff","20%")):
        if not c.get(dst): c[dst] = mix_color(c[base], target, pct)
    alias("purple", "magenta"); alias("bright_purple", "bright_magenta")
    for dst, src in (("color0","background"),("color1","red"),("color2","green"),("color3","yellow"),("color4","blue"),("color5","magenta"),("color6","cyan"),("color7","foreground"),("color8","muted"),("color9","bright_red"),("color10","bright_green"),("color11","bright_yellow"),("color12","bright_blue"),("color13","bright_magenta"),("color14","bright_cyan"),("color15","bright_foreground")): alias(dst, src)
    for k, v in legacy.items():
        if c.get(k): c[v] = c[k]
    mode = c.get("mode") or c.get("theme_type") or ""
    if not mode:
        bh = c.get("background", "")[1:] if HEX6_RE.match(c.get("background", "")) else ""
        mode = "light" if (has_light_mode or (bh and (int(bh[0:2], 16) + int(bh[2:4], 16) + int(bh[4:6], 16)) > 382)) else "dark"
    c["mode"] = c["theme_type"] = mode; return c
def color_to_shell_hex(raw: str, colors: dict[str, str]) -> str:
    c = colors.get(raw.strip(), raw.strip())
    for rx in (HEX68_RE, RGB_HEX_RE, HEX0X_RE):
        if m := rx.match(c): return "#" + m.group(1)
    if m := RGB_DEC_RE.match(c): r, g, b = (min(255, int(m.group(i))) for i in (1, 2, 3)); return f"#{r:02x}{g:02x}{b:02x}"
    return c
def eval_gradient(fn: str, key: str, fallback: str, colors: dict[str, str]) -> str:
    spec = colors[key] if key in colors else (colors[fallback] if fallback in colors else (fallback or key))
    gcolors, angle = [], ""
    for part in spec.split():
        if ANGLE_RE.match(part): angle = part[:-3]
        else: gcolors.append(colors.get(part, part))
    if fn == "hypr_gradient":
        if len(gcolors) <= 1: return f'"{gcolors[0] if gcolors else spec}"'
        q = ", ".join(f'"{c}"' for c in gcolors); return f"{{ colors = {{ {q} }}" + (f", angle = {angle}" if angle else "") + " }"
    if fn == "gradient_start": return color_to_shell_hex(gcolors[0] if gcolors else spec, colors)
    return spec if not gcolors else " ".join(gcolors) + (f" {angle}deg" if angle else "")
def split_lf_lines(raw: bytes) -> list[str]:
    text = raw.decode("utf-8"); return text[:-1].split("\n") if text.endswith("\n") else (text.split("\n") if text else [])
def is_stg(x: Path, sd: Path) -> bool:
    nd = sd / "next-theme"
    return x == nd or nd in x.parents or (x.parent == sd and x.name.startswith((".theme.name.tmp.", ".background.tmp.")))
def hop_link(cur: Path, tgt: str, rest: list[str]) -> tuple[Path, list[str]]:
    return (Path("/"), list(Path(tgt).parts[1:]) + rest) if os.path.isabs(tgt) else (cur.parent, [x for x in tgt.split("/") if x and x != "."] + rest)
def touches_staging(p: Path) -> bool:
    sd, cur, rest, hops = state_dir.resolve(strict=True), Path("/"), list(p.absolute().parts[1:]), 0
    while rest:
        if (seg := rest.pop(0)) in ("", "."): continue
        cur = cur.parent if seg == ".." else cur / seg
        if is_stg(cur, sd): return True
        if seg != ".." and (observed := stat_if_present(cur)) and stat.S_ISLNK(observed.st_mode):
            if (hops := hops + 1) > 40: return True
            cur, rest = hop_link(cur, os.readlink(cur), rest)
    return False
def read_ext(p: Path) -> bytes | None:
    if touches_staging(p): return None
    observed = stat_if_present(p, follow_symlinks=True)
    return p.read_bytes() if observed and stat.S_ISREG(observed.st_mode) else None
def read_virtual(name: str, dirs: set[str], files: dict[str, bytes], links: dict[str, str]) -> bytes | None:
    parts, resolved, hops = [p for p in name.split("/") if p and p != "."], [], 0
    while parts:
        if (seg := parts.pop(0)) == "..":
            if resolved: resolved.pop(); continue
            return read_ext(state_dir.joinpath(*parts))
        if (cand := "/".join(resolved + [seg])) in links:
            if (hops := hops + 1) > 40: return None
            tgt = links[cand]
            if os.path.isabs(tgt): return read_ext(Path(tgt).joinpath(*parts))
            parts = [p for p in tgt.split("/") if p and p != "."] + parts
        elif parts:
            if cand not in dirs: return None
            resolved.append(seg)
        else: return files.get(cand)
    return None
def apply_shell_overrides(dirs: set[str], files: dict[str, bytes], links: dict[str, str]) -> None:
    if (shell_raw := read_virtual("shell.toml", dirs, files, links)) is None: return
    for name in sorted(set(files) | set(links)):
        if "/" in name or not name.startswith("shell.") or not name.endswith(".toml") or name == "shell.toml": continue
        section = name[6:-5]
        if (ov_raw := read_virtual(name, dirs, files, links) if SECTION_NAME_RE.match(section) else None) is None: continue
        body_lines = [ln for ln in split_lf_lines(ov_raw) if not ((m := SECTION_RE.match(ln.rstrip("\r"))) and m.group(1) == section)]
        src_lines, out_lines, in_section, emitted = split_lf_lines(shell_raw), [], False, False
        for ln in src_lines:
            if m := SECTION_RE.match(ln.rstrip("\r")):
                if in_section:
                    if not emitted: out_lines.extend([f"[{section}]", *body_lines]); emitted = True
                    in_section = False
                if m.group(1) == section: in_section = True; continue
            if not in_section: out_lines.append(ln)
        if in_section or not emitted:
            if src_lines: out_lines.append("")
            if not emitted: out_lines.extend([f"[{section}]", *body_lines])
        shell_raw = ("\n".join(out_lines) + ("\n" if out_lines else "")).encode("utf-8")
        links.pop("shell.toml", None); files["shell.toml"] = shell_raw
def overlay_tree(root: Path, dirs: set[str], files: dict[str, bytes], links: dict[str, str], *, from_repo: bool) -> None:
    def put_entry(entry: Path, rel: str) -> None:
        mode = entry.lstat().st_mode
        if stat.S_ISLNK(mode):
            if not from_repo and rel not in dirs: files.pop(rel, None); links[rel] = os.readlink(entry)
        elif stat.S_ISDIR(mode):
            if rel not in files and rel not in links:
                dirs.add(rel)
                for child in sorted(entry.iterdir()):
                    if not (from_repo and child.name.startswith(".")): put_entry(child, f"{rel}/{child.name}")
        elif stat.S_ISREG(mode) and rel not in dirs: links.pop(rel, None); files[rel] = entry.read_bytes()
    for entry in sorted(root.iterdir()):
        if not entry.name.startswith(".") and not (from_repo and (entry.name in DENIED_REPO_FILES or entry.name.endswith(".lua"))):
            put_entry(entry, entry.name)
def input_is_dir(path: Path) -> bool:
    if stat_if_present(path) is None:
        if path != path.parent:
            input_is_dir(path.parent)
        return False
    if not stat.S_ISDIR(path.stat().st_mode):
        raise SystemExit(f"theme input is not a directory: {path}")
    return True
def input_templates(path: Path) -> list[Path]:
    if not input_is_dir(path): return []
    return sorted(entry for entry in path.iterdir() if entry.name.endswith(".tpl"))
def build_expected() -> tuple[set[str], dict[str, bytes], dict[str, str]]:
    if not input_is_dir(source_dir): raise SystemExit(f"missing default omarchy theme directory: {source_dir}")
    dirs: set[str] = set(); files: dict[str, bytes] = {}; links: dict[str, str] = {}
    overlay_tree(source_dir, dirs, files, links, from_repo=False)
    if input_is_dir(user_theme_dir):
        git_dir = None
        if not stat.S_ISLNK(user_theme_dir.lstat().st_mode):
            git_dir = stat_if_present(user_theme_dir / ".git", follow_symlinks=True)
        from_repo = git_dir is not None and stat.S_ISDIR(git_dir.st_mode)
        overlay_tree(user_theme_dir, dirs, files, links, from_repo=from_repo)
    colors_bytes = read_virtual("colors.toml", dirs, files, links)
    if colors_bytes is None: raise SystemExit(f"missing colors.toml in default theme: {source_dir / 'colors.toml'}")
    colors = parse_and_resolve_colors(colors_bytes, read_virtual("light.mode", dirs, files, links) is not None)
    tpl_files = input_templates(user_templates_dir) + input_templates(templates_dir)
    tpl_texts = [(tpl, tpl.read_bytes().decode("utf-8")) for tpl in tpl_files]
    replacements, seen_mix, seen_grad = [], set(), set()
    for key, val in colors.items():
        replacements.extend([(f"{{{{ {key} }}}}", val), (f"{{{{ {key}_strip }}}}", val.lstrip("#"))])
        if HEX6_RE.match(val): replacements.append((f"{{{{ {key}_rgb }}}}", hex_to_rgb(val)))
    for _, text in tpl_texts:
        for m in MIX_RE.finditer(text):
            if (tok := m.group(0)) in seen_mix: continue
            seen_mix.add(tok); fn, sk, ek, amt = tok[2:-2].strip().split(); sv, ev = colors.get(sk, ""), colors.get(ek, "")
            if HEX6_RE.match(sv) and HEX6_RE.match(ev):
                mixed = mix_color(sv, ev, amt)
                replacements.append((tok, mixed.lstrip("#") if fn == "mix_strip" else (hex_to_rgb(mixed) if fn == "mix_rgb" else mixed)))
        for m in GRAD_RE.finditer(text):
            if (tok := m.group(0)) in seen_grad: continue
            seen_grad.add(tok); parts = tok[2:-2].strip().split(None, 2)
            replacements.append((tok, eval_gradient(parts[0], parts[1], parts[2] if len(parts) > 2 else "", colors)))
    for tpl, text in tpl_texts:
        if (out_name := tpl.name[:-4]) not in files and out_name not in links and out_name not in dirs:
            rendered = text
            for old, new in replacements:
                if old in rendered: rendered = rendered.replace(old, new)
            files[out_name] = rendered.encode("utf-8")
    apply_shell_overrides(dirs, files, links)
    for req in ("colors.toml", "hyprland.lua", "shell.toml"):
        if not read_virtual(req, dirs, files, links): raise SystemExit(f"incomplete rendered default theme: missing {req}")
    return dirs, files, links
def is_non_default_user_theme() -> bool:
    marker = stat_if_present(marker_path)
    if marker is None or not stat.S_ISREG(marker.st_mode): return False
    raw = marker_path.read_bytes()
    try: name = raw[:-1].decode("utf-8").strip() if raw.endswith(b"\n") and b"\r" not in raw else ""
    except UnicodeDecodeError: return False
    if not name or name == "tokyo-night": return False
    theme = stat_if_present(current_dir)
    return theme is not None and stat.S_ISDIR(theme.st_mode) and any(current_dir.iterdir())
def is_managed_temp(p: Path) -> bool:
    prefix, tail = p.name[:16], p.name[16:]
    if prefix not in (".background.tmp.", ".theme.name.tmp.") or not (tail and tail.isascii() and tail.isdigit()): return False
    mode = p.lstat().st_mode
    if prefix == ".background.tmp.": return stat.S_ISLNK(mode) and os.readlink(p) == wallpaper_target
    return stat.S_ISREG(mode) and b"tokyo-night\n".startswith(p.read_bytes())
def bg_managed_or_absent() -> bool:
    observed = stat_if_present(bg_path)
    return observed is None or (stat.S_ISLNK(observed.st_mode) and os.readlink(bg_path) == wallpaper_target)
def stat_if_present(path: Path, *, follow_symlinks: bool = False):
    try: return path.stat(follow_symlinks=follow_symlinks)
    except FileNotFoundError: return None
def theme_entries(root: Path):
    pending = [root]
    while pending:
        with os.scandir(pending.pop()) as entries:
            for entry in entries:
                observed = entry.stat(follow_symlinks=False)
                if stat.S_ISDIR(observed.st_mode): pending.append(entry.path)
                yield Path(entry.path), observed
def is_managed_tree(root: Path, dirs: set[str], files: dict[str, bytes], links: dict[str, str], *, strict: bool) -> bool:
    root_info = stat_if_present(root)
    if root_info is None: return True
    if not stat.S_ISDIR(root_info.st_mode): return False
    for p, st in theme_entries(root):
        rel = p.relative_to(root).as_posix()
        if stat.S_ISDIR(st.st_mode): ok = rel in dirs
        elif stat.S_ISLNK(st.st_mode): ok = (rel in links and os.readlink(p) == links[rel]) if strict else (rel in links or rel in files)
        elif stat.S_ISREG(st.st_mode): ok = (rel in files and files[rel].startswith(p.read_bytes())) if strict else (rel in files or rel in links)
        else: ok = False
        if not ok: return False
    return True
def all_temps_managed() -> bool:
    return all(is_managed_temp(p) for p in state_dir.iterdir() if p.name.startswith((".theme.name.tmp.", ".background.tmp.")))
def virtual_links_valid(dirs: set[str], files: dict[str, bytes], links: dict[str, str]) -> bool:
    try:
        sd = state_dir.resolve(); td, bd = sd / "theme", sd / "background"
        for rel in links:
            cur, rest, hops = td, rel.split("/"), 0
            while rest:
                if (seg := rest.pop(0)) in ("", "."): continue
                cur = cur.parent if seg == ".." else cur / seg
                if is_stg(cur, sd): return False
                if cur == td or td in cur.parents:
                    vrel = "" if cur == td else cur.relative_to(td).as_posix()
                    if vrel in links:
                        if (hops := hops + 1) > 40: return False
                        cur, rest = hop_link(cur, links[vrel], rest)
                    elif vrel and ((rest and vrel not in dirs) or (not rest and vrel not in dirs and vrel not in files)): return False
                elif cur == bd:
                    if (hops := hops + 1) > 40: return False
                    cur, rest = Path("/"), list(Path(wallpaper_target).parts[1:]) + rest
                else:
                    st = cur.lstat()
                    if stat.S_ISLNK(st.st_mode):
                        if (hops := hops + 1) > 40: return False
                        cur, rest = hop_link(cur, os.readlink(cur), rest)
                    elif rest and not stat.S_ISDIR(st.st_mode): return False
        return True
    except OSError: return False
def clean_staging_residue(dirs: set[str], files: dict[str, bytes], links: dict[str, str]) -> None:
    if stat_if_present(next_dir) is not None and is_managed_tree(next_dir, dirs, files, links, strict=True): shutil.rmtree(next_dir)
    for p in state_dir.iterdir():
        if is_managed_temp(p): p.unlink(missing_ok=True)
def published_valid() -> bool:
    root = stat_if_present(current_dir)
    if root is None or not stat.S_ISDIR(root.st_mode): return False
    for name in ("colors.toml", "hyprland.lua", "shell.toml"):
        required = current_dir / name
        observed = stat_if_present(required, follow_symlinks=True)
        if observed is None or not stat.S_ISREG(observed.st_mode) or not observed.st_size or touches_staging(required): return False
    return not any(stat.S_ISLNK(info.st_mode) and (stat_if_present(p, follow_symlinks=True) is None or touches_staging(p)) for p, info in theme_entries(current_dir))
def is_exact_tokyo_night(dirs: set[str], files: dict[str, bytes], links: dict[str, str], dir_mode: int, file_mode: int) -> bool:
    mst, cst, bst = (stat_if_present(p) for p in (marker_path, current_dir, bg_path))
    if not mst or not stat.S_ISREG(mst.st_mode) or stat.S_IMODE(mst.st_mode) != file_mode or marker_path.read_bytes() != b"tokyo-night\n": return False
    if not bst or not stat.S_ISLNK(bst.st_mode) or os.readlink(bg_path) != wallpaper_target: return False
    if not cst or not stat.S_ISDIR(cst.st_mode) or stat.S_IMODE(cst.st_mode) != dir_mode: return False
    found_dirs, found_files, found_links = set(), set(), set()
    for p, pst in theme_entries(current_dir):
        rel = p.relative_to(current_dir).as_posix()
        if stat.S_ISLNK(pst.st_mode) and links.get(rel) == os.readlink(p): found_links.add(rel)
        elif stat.S_ISDIR(pst.st_mode) and stat.S_IMODE(pst.st_mode) == dir_mode: found_dirs.add(rel)
        elif stat.S_ISREG(pst.st_mode) and stat.S_IMODE(pst.st_mode) == file_mode and rel in files and p.read_bytes() == files[rel]: found_files.add(rel)
        else: return False
    return found_dirs == dirs and found_files == set(files) and found_links == set(links)
if is_non_default_user_theme(): raise SystemExit(0)
cur_umask = os.umask(0o077); os.umask(cur_umask)
dir_mode, file_mode = 0o777 & ~cur_umask, 0o666 & ~cur_umask
state_dir.mkdir(parents=True, exist_ok=True); lock_path.parent.mkdir(parents=True, exist_ok=True)
try: lock_fd = os.open(lock_path, os.O_RDONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
except FileExistsError: lock_fd = os.open(lock_path, os.O_RDONLY | os.O_NONBLOCK)
with os.fdopen(lock_fd, "rb") as lock_file:
    fcntl.flock(lock_file, fcntl.LOCK_EX)
    if is_non_default_user_theme(): raise SystemExit(0)
    try:
        dirs, files, links = build_expected()
        if not (bg_managed_or_absent() and is_managed_tree(current_dir, dirs, files, links, strict=False) and is_managed_tree(next_dir, dirs, files, links, strict=True) and all_temps_managed() and virtual_links_valid(dirs, files, links)):
            raise SystemExit("refusing to overwrite unmanaged owner state")
        fast_start = is_exact_tokyo_night(dirs, files, links, dir_mode, file_mode) and published_valid()
        if fast_start:
            clean_staging_residue(dirs, files, links)
            if stat_if_present(next_dir) is not None: raise OSError("theme staging cleanup incomplete")
    except BaseException:
        marker_path.unlink(missing_ok=True)
        raise
    if fast_start: raise SystemExit(0)
    marker_path.unlink(missing_ok=True)
    try:
        clean_staging_residue(dirs, files, links)
        next_dir.mkdir(parents=True)
        for rel_d in sorted(dirs): (next_dir / rel_d).mkdir(parents=True, exist_ok=True)
        for rel_f, data in sorted(files.items()): (next_dir / rel_f).write_bytes(data)
        for rel_l, tgt in sorted(links.items()): os.symlink(tgt, next_dir / rel_l)
        if stat_if_present(current_dir) is not None: shutil.rmtree(current_dir)
        os.replace(next_dir, current_dir)
        tmp_bg = state_dir / f".background.tmp.{os.getpid()}"
        tmp_bg.unlink(missing_ok=True); os.symlink(wallpaper_target, tmp_bg)
        os.replace(tmp_bg, bg_path)
        if not published_valid(): raise SystemExit("incomplete published default theme")
        tmp_marker = state_dir / f".theme.name.tmp.{os.getpid()}"
        tmp_marker.write_bytes(b"tokyo-night\n")
        os.replace(tmp_marker, marker_path)
    except BaseException:
        clean_staging_residue(dirs, files, links); raise
PY
then :; else exit 1; fi
children=()
# shellcheck disable=SC2329 # Invoked by the desktop signal/exit traps.
stop() {
  local status=$?
  trap - EXIT INT TERM
  if ((status != 0)); then
    if [[ "$startup_stage" != compositor_ready ]]; then
      printf 'omarchy desktop startup failed failure_stage=%s failure_reason=launcher_exit elapsed_ms=%s\n' \
        "$startup_stage" "$(( (${EPOCHREALTIME/./} - startup_started_us) / 1000 ))" >&3
    fi
    {
      printf 'Viewer display: %s\n' "$DISPLAY"
      xwininfo -root -tree || true
      for id in $(xdotool search --name '.' 2>/dev/null || true); do
        xprop -id "$id" WM_CLASS WM_NAME _NET_WM_NAME _NET_WM_PID || true
      done
    } >/tmp/cma-x11-windows.log 2>&1
  fi
  kill "${browser_manager:-}" "${children[@]}" 2>/dev/null || true
  wait "${children[@]}" 2>/dev/null || true
  if [[ -n "${browser_manager:-}" ]]; then
    wait "$browser_manager" || {
      local manager_status=$?
      printf 'desktop browser manager exited with status %d during shutdown\n' "$manager_status" >&2
      exit "$manager_status"
    }
  fi
}
trap stop EXIT INT TERM
python3 /usr/local/bin/cma-desktop-browser --serve "$CMA_DESKTOP_OWNER_PID" --wayland </dev/null >/tmp/cma-browser-manager.log 2>&1 9>&- &
browser_manager=$!
export WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 WLR_RENDERER=pixman WLR_RENDERER_ALLOW_SOFTWARE=1
for device in /dev/dri/renderD*; do
  if [[ -r "$device" && -w "$device" ]]; then
    export WLR_RENDERER=gles2 WLR_RENDER_DRM_DEVICE="$device"
    break
  fi
done
# VKMS primary-node dumb buffers work with Mesa software rendering. The vgem render node denies MODE_CREATE_DUMB.
device=$(python3 /usr/share/cma-omarchy/graphics-device.py)
[[ -z "$device" ]] || export WLR_RENDERER=gles2 WLR_RENDER_DRM_DEVICE="$device"
[[ "$WLR_RENDERER" != pixman ]] || export AQ_WL_SHM=1
mkdir -p /tmp/cma-labwc
cat > /tmp/cma-labwc/rc.xml <<'XML'
<labwc_config>
  <keyboard><keybind key="W-F35"><action name="None" /></keybind></keyboard>
  <mouse><context name="Root"><mousebind button="Left" action="Press"><action name="None" /></mousebind></context></mouse>
  <windowRules><windowRule identifier="aquamarine" serverDecoration="no" /></windowRules>
</labwc_config>
XML
startup_event host_compositor
labwc --config-dir /tmp/cma-labwc --debug >/tmp/cma-labwc.log 2>&1 &
children+=("$!")
export WAYLAND_DISPLAY=wayland-0
# A stale socket can survive a crash. Wait for the replacement to accept connections and apply the output mode.
output_deadline=$((SECONDS + 10))
until [[ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]] &&
    timeout 2s wlr-randr --output HEADLESS-1 --custom-mode 1280x800@30Hz >/tmp/cma-wlr-randr.log 2>&1; do
  if ! kill -0 "${children[0]}" || ((SECONDS >= output_deadline)); then
    printf 'Wayland compositor did not configure the headless output\n' >&2
    exit 1
  fi
  sleep 0.1
done
rfb_listener=(127.0.0.1 5900)
rfb_viewer=127.0.0.1:5900
if [[ -n "$rfb_socket" ]]; then
  rfb_listener=(--unix-socket "$rfb_socket")
  rfb_viewer="$rfb_socket"
fi
startup_event rfb_listener
wayvnc --config /dev/null --output HEADLESS-1 --max-fps 30 "${rfb_listener[@]}" >/tmp/cma-wayvnc.log 2>&1 &
children+=("$!")
python3 -c 'import os,socket,sys,time
rfb,pid=sys.argv[1],int(sys.argv[2])
deadline=time.monotonic()+10
while True:
    os.kill(pid,0)
    try:
        if open(f"/proc/{pid}/stat").read().rsplit(")",1)[1].split()[0] in ("Z","X"):
            sys.exit(1)
    except OSError:
        pass
    try:
        if rfb:
            with socket.socket(socket.AF_UNIX) as stream:
                stream.settimeout(.1)
                stream.connect(rfb)
        else:
            socket.create_connection(("127.0.0.1",5900),.1).close()
        break
    except OSError:
        if time.monotonic()>=deadline:
            sys.exit(1)
        time.sleep(.05)' "$rfb_socket" "${children[1]}"
startup_event capture_helper
env -u WAYLAND_DISPLAY FLTK_BACKEND=x11 vncviewer -display :99 -Shared -SecurityTypes None -FullScreen=0 \
  -RemoteResize=0 -ShortcutModifiers= -AcceptClipboard=0 -SendClipboard=0 \
  -geometry 1280x800+0+0 "$rfb_viewer" >/tmp/cma-vncviewer.log 2>&1 &
children+=("$!")
for ((i=0;i<100;i++)); do
  window=$(xdotool search --onlyvisible --pid "${children[2]}" | head -1 || true)
  [[ -z "$window" ]] || break
  kill -0 "${children[2]}"
  sleep 0.1
done
[[ -n "$window" ]]
xdotool set_window --name CMA-Omarchy-Transport "$window"
xdotool windowsize "$window" 1280 800 windowmove "$window" 0 0
startup_event compositor_output
AQ_WL_FULLSCREEN=1 Hyprland --config /usr/share/cma-omarchy/hyprland.lua >/tmp/cma-hyprland.log 2>&1 &
children+=("$!")
hypr_pid=$!
for ((i=0;i<300;i++)); do
  instance=$(hyprctl instances -j 2>/dev/null | jq -r '.[0].instance // empty' || true)
  [[ -z "$instance" ]] || break
  kill -0 "$hypr_pid"
  sleep 0.1
done
[[ -n "$instance" ]]
export HYPRLAND_INSTANCE_SIGNATURE="$instance"
printf '%s\n' "$instance" > "$XDG_RUNTIME_DIR/cma-hyprland-instance"
for ((i=0;i<100;i++)); do
  hyprctl -j monitors 2>/dev/null | jq -e 'any(.[]; (.name | startswith("WAYLAND-")) and .width == 1280 and .height == 800)' >/dev/null && break
  kill -0 "$hypr_pid"
  sleep 0.1
done
hyprctl -j monitors | tee /tmp/cma-hyprland-monitors.log | jq -e 'any(.[]; (.name | startswith("WAYLAND-")) and .width == 1280 and .height == 800)' >/dev/null
startup_event browser_window
for ((i=0;i<300;i++)); do
  hyprctl -j clients 2>/dev/null | jq -e 'any(.[]; .class | ascii_downcase | contains("chromium"))' >/dev/null && break
  kill -0 "$hypr_pid"
  sleep 0.1
done
hyprctl -j clients | jq -e 'any(.[]; .class | ascii_downcase | contains("chromium"))' >/dev/null
xdotool windowfocus --sync "$window"
touch -- "$desktop_ready_file"
startup_event compositor_ready
wait -n "${children[@]}" "$browser_manager"
exit 1
