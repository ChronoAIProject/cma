import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

// Source and archive fixtures share the runner's registry parser.
const registry = fileURLToPath(new URL('mongo-contract-registry.py', import.meta.url));
export const requiredPrefixes = JSON.parse(execFileSync('python3', [registry, '--prefixes'], {encoding: 'utf8'}));
export const requiredSuiteFilter = execFileSync('python3', [registry, '--filter'], {encoding: 'utf8'}).trim();
