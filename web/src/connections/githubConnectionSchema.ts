import { ProtocolError } from '../api-client/errors';
import { array, nullable, object, record, text, type Output } from '../api-client/schema';
import { connectionUrl } from './client';

const connectionId = /^[A-Za-z0-9_-]{1,128}$/;
const scopes = nullable(array(text));
const accountSchema = object({ login: text, observed_scopes: scopes });
const connectionSchema = object({
  id: text,
  label: text,
  granted_scopes: scopes,
  manage_url: text,
});

function optionalAccount(value: unknown) {
  try {
    const account = accountSchema(value);
    if (
      /^[A-Za-z0-9_-]{1,100}$/.test(account.login) &&
      (account.observed_scopes?.length ?? 0) <= 100
    )
      return account;
  } catch (error) {
    if (!(error instanceof ProtocolError)) throw error;
    // Account observation is optional evidence, independent of inventory.
  }
  return undefined;
}

export function isGitHubConnectionId(value: string): boolean {
  return connectionId.test(value);
}

export function githubManagementUrl(raw: string, id?: string, origin?: string) {
  if (id !== undefined && !isGitHubConnectionId(id)) return undefined;
  const url = connectionUrl(raw);
  const path = id === undefined ? '/keys' : `/keys/${id}`;
  return url && url === new URL(path, origin ?? url).href ? url : undefined;
}

function choice(value: unknown, manageUrl: string) {
  const row = connectionSchema(value);
  const href = githubManagementUrl(row.manage_url, row.id, manageUrl);
  if (!href || !row.label.trim()) throw new ProtocolError('invalid GitHub connection');
  return { ...row, manage_url: href, account: optionalAccount(record(value).account) };
}

export type GitHubConnection = Omit<ReturnType<typeof choice>, 'manage_url' | 'account'> & {
  readonly manage_url?: string;
  readonly account?: { readonly login: string; readonly accountKey?: string };
  readonly observedScopes?: readonly string[] | null;
  readonly state?: 'active' | 'inactive' | 'revoked' | 'unknown';
};
const reportSchema = object({ owner: text, github: record });
type Inventory = Output<typeof reportSchema>['github'];

export type GitHubInventory =
  | {
      readonly kind: 'available';
      readonly manageUrl?: string;
      readonly rows: readonly GitHubConnection[];
    }
  | { readonly kind: 'unavailable'; readonly manageUrl?: string };

function parseInventory(github: Inventory, manageUrl: string): GitHubInventory {
  const entries = github.connections;
  if (!Array.isArray(entries) || entries.length > 12) return { kind: 'unavailable', manageUrl };
  const rows = entries.map((entry: unknown): GitHubConnection => {
    const row = choice(entry, manageUrl);
    return { ...row, observedScopes: row.account?.observed_scopes };
  });
  if (new Set(rows.map((row) => row.id)).size !== rows.length)
    return { kind: 'unavailable', manageUrl };
  return { kind: 'available', manageUrl, rows };
}

export function parseGitHubInventory(value: unknown, owner: string): GitHubInventory {
  let manageUrl: string | undefined;
  try {
    const report = reportSchema(value);
    if (report.owner !== owner) return { kind: 'unavailable' };
    manageUrl = githubManagementUrl(text(report.github.manage_url));
    if (manageUrl) return parseInventory(report.github, manageUrl);
  } catch (error) {
    if (!(error instanceof ProtocolError)) throw error;
  }
  return { kind: 'unavailable', manageUrl };
}
