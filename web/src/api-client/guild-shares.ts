import type { ResolvedConfig } from './config.js';
import type { OperationOptions } from './http.js';
import {
  command,
  input,
  query,
  read,
  segment,
  type CommandOptions,
  type PageOptions,
} from './resources.js';
import {
  array,
  enumeration,
  integer,
  nullable,
  object,
  positiveInteger,
  text,
  type Output,
} from './schema.js';

const share = object({
  share_id: text,
  guild_workspace_id: text,
  current_agent_id: text,
  agent_lineage: array(text),
  state: enumeration('active', 'cancelled', 'closed'),
  mapping_version: positiveInteger,
  created_at: text,
  updated_at: text,
});
const sharePage = object({ items: array(share), next: nullable(text) });
const creation = object({ guild_workspace_id: text, agent_id: text });
const version = object({ expected_version: positiveInteger });
const replacement = object({ expected_version: positiveInteger, agent_id: text });
const launchGrant = object({
  grant_id: text,
  share_id: text,
  guild_workspace_id: text,
  agent_id: text,
  mapping_version: positiveInteger,
  access: enumeration('owner'),
  state: enumeration('active', 'ended'),
  end: nullable(
    object({
      reason: enumeration(
        'revoked',
        'expired',
        'share_changed',
        'exhausted',
        'removed_from_workspace',
      ),
      at: text,
      phase: enumeration('stopping', 'done'),
    }),
  ),
  granted_at: text,
  expires_at: text,
  daily_limit: nullable(positiveInteger),
  total_limit: nullable(positiveInteger),
  used_today: integer,
  used_total: integer,
  usage_day: text,
  resets_at: text,
});
const launchGrantPage = object({ items: array(launchGrant), next: nullable(text) });
const launchUse = object({
  use_id: text,
  grant_id: text,
  use_key: text,
  state: enumeration('admitted', 'started', 'ended', 'stopped', 'refused'),
  refusal: nullable(text),
  admitted_at: text,
  started_at: nullable(text),
  settled_at: nullable(text),
});
const launchUsePage = object({ items: array(launchUse), next: nullable(text) });
const launchGranting = object({
  expected_version: positiveInteger,
  access: text,
  expires_at: text,
});

/** One continuing Agent shared with one Guild workspace under a lasting id. */
export type GuildShare = Output<typeof share>;
export type GuildSharePage = Output<typeof sharePage>;
export interface GuildShareCreation {
  readonly guild_workspace_id: string;
  readonly agent_id: string;
}
/** `expected_version` is the `mapping_version` the change is based on. */
export interface GuildShareVersion {
  readonly expected_version: number;
}
export interface GuildShareReplacement extends GuildShareVersion {
  readonly agent_id: string;
}
/**
 * One decision to let Guild start the shared Agent. `end` is null while the
 * grant is active, and an ended grant never becomes active again. `used_today`
 * counts the UTC day `usage_day` and returns to zero at `resets_at`, the next
 * 00:00 UTC. A null limit is not configured, and nothing can start.
 */
export type GuildLaunchGrant = Output<typeof launchGrant>;
export type GuildLaunchGrantPage = Output<typeof launchGrantPage>;
/**
 * One run Guild asked for under a grant. `refused` never started and never
 * will; `stopped` was interrupted. The task Guild sent is not part of it.
 */
export type GuildLaunchUse = Output<typeof launchUse>;
export type GuildLaunchUsePage = Output<typeof launchUsePage>;
/** `expires_at` is a UTC time such as `2026-12-31T00:00:00Z`, at most 30 days ahead. */
export interface GuildLaunchGranting extends GuildShareVersion {
  readonly access: 'owner';
  readonly expires_at: string;
}

/** The signed-in owner's Guild shares. Agent keys and delegated tokens are refused. */
export class GuildShares {
  constructor(private readonly config: ResolvedConfig) {}

  /** Every state, in share id order. `next` is null once a page is not full. */
  list(options: PageOptions = {}): Promise<GuildSharePage> {
    const { cursor, limit, ...operation } = options;
    return read(
      this.config,
      query('/api/v1/guild-shares', { limit, cursor }),
      sharePage,
      operation,
    );
  }

  /** Repeating the request returns the existing share and changes nothing. */
  create(body: GuildShareCreation, options: OperationOptions = {}): Promise<GuildShare> {
    input(creation, body);
    return read(this.config, '/api/v1/guild-shares', share, {
      ...options,
      method: 'POST',
      body,
      expectedStatus: [200, 201],
    });
  }

  read(id: string, options: OperationOptions = {}): Promise<GuildShare> {
    return read(this.config, `/api/v1/guild-shares/${segment(id)}`, share, options);
  }

  /** Stop sharing. The share keeps its id and can be restored. */
  cancel(id: string, body: GuildShareVersion, options: OperationOptions = {}): Promise<GuildShare> {
    input(version, body);
    return this.change(id, 'cancel', body, options);
  }

  restore(
    id: string,
    body: GuildShareVersion,
    options: OperationOptions = {},
  ): Promise<GuildShare> {
    input(version, body);
    return this.change(id, 'restore', body, options);
  }

  /** Declare that another of the owner's Agents continues the shared one. */
  replaceAgent(
    id: string,
    body: GuildShareReplacement,
    options: OperationOptions = {},
  ): Promise<GuildShare> {
    input(replacement, body);
    return this.change(id, 'replace-agent', body, options);
  }

  /** Every launch grant of the share, newest first, ended ones included. */
  launchGrants(id: string, options: PageOptions = {}): Promise<GuildLaunchGrantPage> {
    const { cursor, limit, ...operation } = options;
    return read(
      this.config,
      query(`/api/v1/guild-shares/${segment(id)}/launch-grants`, { limit, cursor }),
      launchGrantPage,
      operation,
    );
  }

  /**
   * Let Guild start the shared Agent until `expires_at`. A share holds one
   * active grant, and any change to the share ends it. Repeating
   * `idempotencyKey` returns the grant it created as it stands.
   */
  grantLaunch(
    id: string,
    body: GuildLaunchGranting,
    options: CommandOptions,
  ): Promise<GuildLaunchGrant> {
    input(launchGranting, body);
    return read(this.config, `/api/v1/guild-shares/${segment(id)}/launch-grants`, launchGrant, {
      ...command(options),
      method: 'POST',
      body,
      expectedStatus: [200, 201],
    });
  }

  /** End a launch grant now. Repeating it returns the grant as it stands. */
  revokeLaunchGrant(
    id: string,
    grantId: string,
    options: OperationOptions = {},
  ): Promise<GuildLaunchGrant> {
    const path = `/api/v1/guild-shares/${segment(id)}/launch-grants/${segment(grantId)}/revoke`;
    return read(this.config, path, launchGrant, { ...options, method: 'POST' });
  }

  /** The runs Guild asked for under one launch grant, in use id order. */
  launchUses(id: string, grantId: string, options: PageOptions = {}): Promise<GuildLaunchUsePage> {
    const { cursor, limit, ...operation } = options;
    const path = `/api/v1/guild-shares/${segment(id)}/launch-grants/${segment(grantId)}/uses`;
    return read(this.config, query(path, { limit, cursor }), launchUsePage, operation);
  }

  private change(
    id: string,
    action: 'cancel' | 'restore' | 'replace-agent',
    body: unknown,
    options: OperationOptions,
  ): Promise<GuildShare> {
    return read(this.config, `/api/v1/guild-shares/${segment(id)}/${action}`, share, {
      ...options,
      method: 'POST',
      body,
    });
  }
}
