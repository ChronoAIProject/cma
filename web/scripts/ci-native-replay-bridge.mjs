import { fileURLToPath } from 'node:url';

const bridge = fileURLToPath(new URL('../../api/target/debug/cma-codex-acp', import.meta.url));

// The producer launches a Node entry point. Replacing the process preserves
// its JSON-RPC pipes, process group, signals and exit code.
process.execve(bridge, [bridge], process.env);
