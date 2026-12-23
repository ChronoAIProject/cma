import type { ResolvedConfig } from './config.js';
import type { OperationOptions } from './http.js';
import { input, query, read, segment, type PageOptions } from './resources.js';
import {
  array,
  enumeration,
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
