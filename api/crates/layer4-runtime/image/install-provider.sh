#!/bin/sh
# Frozen shallow installs retain the native paths covered by provider checks.
set -eu
# Codex 0.165 disables the existing checklist tool unless explicitly configured.
# Disable unused startup background probes (featured plugin fetch, login-shell
# snapshot fork, update checks) that add ~250-400 ms per Agent cold start.
mkdir -p /etc/codex
cat > /etc/codex/config.toml <<'EOF'
check_for_update_on_startup = false

[tools.update_plan]
enabled = true

[features]
plugins = false
shell_snapshot = false
in_app_updates = false
EOF
if [ "${RUNTIME_DESKTOP}" = "1" ]; then
  CODEX_VERSION="${DESKTOP_CODEX_VERSION}"
  CODEX_NATIVE_SHA256_AMD64="${DESKTOP_CODEX_NATIVE_SHA256_AMD64}"
  CODEX_NATIVE_SHA256_ARM64="${DESKTOP_CODEX_NATIVE_SHA256_ARM64}"
  CODEX_LAUNCHER_SHA256="${DESKTOP_CODEX_LAUNCHER_SHA256}"
  printf 'computer_use = true\n' >> /etc/codex/config.toml
fi
inputs=/tmp/cma-image-inputs/provider
if [ "${RUNTIME_DESKTOP}" = "1" ]; then inputs=/tmp/cma-image-inputs/desktop-provider; fi
mkdir /tmp/provider-install
cp "$inputs/package.json" "$inputs/package-lock.json" /tmp/provider-install/
npm ci --prefix /tmp/provider-install --install-strategy=shallow --ignore-scripts --no-audit --no-fund
# The bridge imports Zod's published modules. Its upstream source tests carry
# example credentials and must stay outside the payload copied into the image.
zod_source=/tmp/provider-install/node_modules/@agentclientprotocol/codex-acp/node_modules/zod/src/v4
rm -rf "$zod_source/classic/tests" "$zod_source/mini/tests"
cp -a /tmp/provider-install/node_modules/@openai /usr/local/lib/node_modules/
cp -a /tmp/provider-install/node_modules/@agentclientprotocol /usr/local/lib/node_modules/
ln -s ../lib/node_modules/@openai/codex/bin/codex.js /usr/local/bin/codex
ln -s ../lib/node_modules/@agentclientprotocol/codex-acp/dist/index.js /usr/local/bin/codex-acp
rm -rf /tmp/provider-install
npm cache clean --force
test "$(node -p "require('/usr/local/lib/node_modules/@openai/codex/package.json').version")" = "${CODEX_VERSION}"
test "$(node -p "require('/usr/local/lib/node_modules/@agentclientprotocol/codex-acp/package.json').version")" = "${CODEX_ACP_VERSION}"
test "$(codex --version)" = "codex-cli ${CODEX_VERSION}"
echo "${CODEX_LAUNCHER_SHA256}  /usr/local/lib/node_modules/@openai/codex/bin/codex.js" | sha256sum -c -
echo "${CODEX_ACP_UPSTREAM_SHA256}  /usr/local/lib/node_modules/@agentclientprotocol/codex-acp/dist/index.js" | sha256sum -c -
case "${TARGETARCH}" in
  amd64)
    target=x86_64-unknown-linux-musl
    platform=x64
    upstream="${CODEX_UPSTREAM_NATIVE_SHA256_AMD64}"
    package_sha="${CODEX_FORK_PACKAGE_SHA256_AMD64}"
    native_sha="${CODEX_NATIVE_SHA256_AMD64}"
    host_sha="${CODEX_FORK_CODE_MODE_SHA256_AMD64}"
    bwrap_sha="${CODEX_FORK_BWRAP_SHA256_AMD64}"
    rg_sha="${CODEX_FORK_RG_SHA256_AMD64}"
    ;;
  arm64)
    target=aarch64-unknown-linux-musl
    platform=arm64
    upstream="${CODEX_UPSTREAM_NATIVE_SHA256_ARM64}"
    package_sha="${CODEX_FORK_PACKAGE_SHA256_ARM64}"
    native_sha="${CODEX_NATIVE_SHA256_ARM64}"
    host_sha="${CODEX_FORK_CODE_MODE_SHA256_ARM64}"
    bwrap_sha="${CODEX_FORK_BWRAP_SHA256_ARM64}"
    rg_sha="${CODEX_FORK_RG_SHA256_ARM64}"
    ;;
  *) echo "unsupported TARGETARCH: ${TARGETARCH}" >&2; exit 1 ;;
esac
vendor="/usr/local/lib/node_modules/@openai/codex/node_modules/@openai/codex-linux-${platform}/vendor/${target}"
echo "${upstream}  ${vendor}/bin/codex" | sha256sum -c -
# Keep the locked 0.165.0 launcher and vendor resources, and replace every
# executable in the reviewed native package with the corresponding fork build.
archive=/tmp/codex-package.tar.gz
curl -fsSL -o "$archive" "https://github.com/ChronoAIProject/codex/releases/download/${CODEX_FORK_RELEASE}/codex-package-${target}.tar.gz"
python3 /tmp/install-codex-package.py "$archive" "$package_sha" "$target" "$CODEX_VERSION" "$vendor" \
  "$native_sha" "$host_sha" "$bwrap_sha" "$rg_sha"
rm -f "$archive"
ln -s "${vendor}/bin/codex" /usr/local/bin/codex-native
for helper in "${vendor}/codex-path"/*; do
  [ -e "$helper" ] && ln -sf "$helper" "/usr/local/bin/$(basename "$helper")"
done
test "$(codex --version)" = "codex-cli ${CODEX_VERSION}"
test "$(codex-native --version)" = "codex-cli ${CODEX_VERSION}"

# Pre-migrate empty, user-agnostic Codex SQLite stores and system skills at
# build time so fresh Agent homes skip 78 SQLx WAL migrations and 60+ skill
# extractions on cold start.
seed=/tmp/cma-agent-home-template-seed
template=/usr/local/share/cma-agent-home-template
rm -rf "$seed" "$template"
mkdir -p "$seed" "$template/skills"
cat > "$seed/config.toml" <<'EOF'
check_for_update_on_startup = false
model = "gpt-6"
model_provider = "cma_seed"
web_search = "disabled"

[tools.update_plan]
enabled = true

[features]
plugins = false
shell_snapshot = false
in_app_updates = false

[model_providers.cma_seed]
name = "CMA Build Seed"
base_url = "http://127.0.0.1:9/v1"
wire_api = "responses"
requires_openai_auth = false
EOF
node - /usr/local/bin/codex-native "$seed" <<'EOF'
const { spawn } = require("node:child_process");
const { createInterface } = require("node:readline");
const [bin, seedDir] = process.argv.slice(2);
const child = spawn(bin, ["app-server"], {
  cwd: seedDir,
  env: { ...process.env, CODEX_HOME: seedDir, HOME: seedDir },
  stdio: ["pipe", "pipe", "pipe"],
});
const timer = setTimeout(() => { child.kill("SIGKILL"); process.exit(1); }, 30000);
const rl = createInterface({ input: child.stdout });
const pending = new Map();
let seq = 0;
rl.on("line", (line) => {
  const msg = JSON.parse(line);
  if (msg.id && pending.has(msg.id)) {
    const fn = pending.get(msg.id);
    pending.delete(msg.id);
    fn(msg);
  }
});
const call = (method, params) => new Promise((resolve, reject) => {
  const id = ++seq;
  pending.set(id, (msg) => (msg.error ? reject(msg.error) : resolve(msg.result)));
  child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
});
(async () => {
  await call("initialize", { capabilities: { experimentalApi: true }, clientInfo: { name: "cma-seed", version: "1.0" } });
  child.stdin.write(JSON.stringify({ jsonrpc: "2.0", method: "initialized", params: {} }) + "\n");
  const started = await call("thread/start", { cwd: seedDir, modelProvider: "cma_seed" });
  await call("thread/name/set", { threadId: started.thread.id, name: "New Agent" });
  child.stdin.end();
  child.on("close", (code) => { clearTimeout(timer); process.exit(code ?? 0); });
})().catch((err) => { console.error(err); child.kill("SIGKILL"); process.exit(1); });
EOF
python3 -B - "$seed" "$template" <<'PY'
import glob, os, shutil, sqlite3, sys

seed, template = sys.argv[1], sys.argv[2]
dbs = sorted(glob.glob(os.path.join(seed, "*.sqlite")))
names = {os.path.basename(p) for p in dbs}
assert "state_5.sqlite" in names and "thread_history_1.sqlite" in names, f"missing expected stores: {sorted(names)}"

KEEP_TABLES = {
    "state_5.sqlite": {"_sqlx_migrations", "backfill_state", "thread_sections"},
    "memories_1.sqlite": {"_sqlx_migrations", "consolidation_progress"},
    "logs_2.sqlite": {"_sqlx_migrations", "sqlite_sequence"},
    "queue_1.sqlite": {"_sqlx_migrations", "sqlite_sequence"},
    "goals_1.sqlite": {"_sqlx_migrations"},
    "thread_history_1.sqlite": {"_sqlx_migrations"},
}

for path in dbs:
    name = os.path.basename(path)
    conn = sqlite3.connect(path)
    tables = [r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")]
    keep = KEEP_TABLES.get(name, {"_sqlx_migrations"})
    for table in tables:
        if table not in keep:
            conn.execute(f'DELETE FROM "{table}"')
    if name == "state_5.sqlite" and "backfill_state" in tables:
        conn.execute("UPDATE backfill_state SET last_watermark = NULL, last_success_at = 0, updated_at = 0")
    if "sqlite_sequence" in tables and "sqlite_sequence" in keep:
        conn.execute("UPDATE sqlite_sequence SET seq = 0")
    conn.commit()
    for table in tables:
        if table not in keep:
            count = conn.execute(f'SELECT count(*) FROM "{table}"').fetchone()[0]
            assert count == 0, f"{name}.{table} retained {count} rows"
    conn.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    conn.close()
    shutil.copy2(path, os.path.join(template, name))

sys_skills_src = os.path.join(seed, "skills", ".system")
sys_skills_dst = os.path.join(template, "skills", ".system")
shutil.copytree(sys_skills_src, sys_skills_dst, symlinks=False)
marker = os.path.join(sys_skills_dst, ".codex-system-skills.marker")
assert os.path.isfile(marker) and os.path.getsize(marker) > 0, "missing system skills marker"
for forbidden in ("config.toml", "installation_id", "auth.json", "sessions", "session_index.jsonl", "thread-writer-locks"):
    assert not os.path.exists(os.path.join(template, forbidden)), f"unexpected template entry: {forbidden}"
for root_dir, dirs, files in os.walk(template):
    for entry in dirs + files:
        full = os.path.join(root_dir, entry)
        assert not os.path.islink(full), f"template must not contain symlinks: {full}"
PY
chown -R root:root "$template"
find "$template" -type d -exec chmod 0755 {} +
find "$template" -type f -exec chmod 0644 {} +
rm -rf "$seed"
