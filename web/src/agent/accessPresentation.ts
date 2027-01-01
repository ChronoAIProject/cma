import { useState } from 'react';
import type { CatalogRead } from '../data/profiles/pickers';
import type { ServiceCatalogEntry } from '../profiles/client';
import { githubName } from '../vocabulary/needs';
import type { AgentAccessRequest } from './accessRequests';
import { REQUIRED_AGENT_SCOPES } from './requiredScopes';

export type ApprovalEvidence =
  | {
      readonly key: string;
      readonly sandboxId: string | undefined;
      readonly scope: ApprovedScope;
    }
  | undefined;

export interface AccessServiceRow {
  readonly id: string;
  readonly label: string;
  readonly state: 'Requested' | 'Required' | 'Already granted';
}

const requiredServiceLabels: ReadonlyMap<string, string> = new Map([
  ['chrono-llm-public', 'CMA model access'],
  ['ornn-api', 'Ornn'],
]);

export function accessServiceScope({
  proposed,
  requested = proposed,
  confirmedGrants,
  catalog,
  reviewGithubConnection,
  unavailableLabel = 'Service unavailable',
}: {
  readonly proposed: readonly string[];
  readonly requested?: readonly string[];
  readonly confirmedGrants: readonly string[];
  readonly catalog: readonly ServiceCatalogEntry[] | undefined;
  readonly reviewGithubConnection: boolean;
  readonly unavailableLabel?: string;
}) {
  const confirmed = new Set(confirmedGrants);
  const names = new Map(catalog?.map(({ id, name }) => [id, name.trim()]));
  const additions: AccessServiceRow[] = [];
  const unchanged: AccessServiceRow[] = [];
  const missing: string[] = [];
  let unnamedAddition = false;

  for (const id of new Set(proposed)) {
    const required = requiredServiceLabels.get(id);
    const name = required ?? names.get(id);
    if (confirmed.has(id) && !(id === 'api-github' && reviewGithubConnection)) {
      unchanged.push({ id, label: name || unavailableLabel, state: 'Already granted' });
      continue;
    }

    // A display fallback is never evidence that this service can be granted.
    if (!name) unnamedAddition = true;
    let label = name || unavailableLabel;
    if (!name && requested.includes(id) && !confirmed.has(id)) {
      label = id === 'api-github' ? githubName : id;
      if (catalog && !names.has(id)) {
        missing.push(label);
        label += ' (not connected)';
      }
    }
    additions.push({ id, label, state: required ? 'Required' : 'Requested' });
  }

  const missingServices = missing.length
    ? {
        title: `${missing.join(', ')} (not connected)`,
        message: `Connect ${new Intl.ListFormat('en').format(missing)} before approving access.`,
      }
    : undefined;
  return { additions, unchanged, unnamedAddition, missingServices };
}

export type AccessServiceScope = ReturnType<typeof accessServiceScope>;

export interface ApprovedScope {
  readonly services: AccessServiceScope;
  readonly connection: { readonly label: string | undefined } | undefined;
}

export function approvedServiceScope(
  scope: Omit<
    Parameters<typeof accessServiceScope>[0],
    'unavailableLabel' | 'reviewGithubConnection' | 'requested'
  >,
  connection: ApprovedScope['connection'],
): ApprovedScope {
  return {
    services: accessServiceScope({
      ...scope,
      requested: [],
      reviewGithubConnection: connection !== undefined,
      unavailableLabel: 'Service name unavailable',
    }),
    connection,
  };
}

export function catalogDecision(
  catalog: CatalogRead,
  request: AgentAccessRequest,
  granted: readonly string[],
) {
  if (catalog.kind !== 'complete') return catalog.kind;
  const retained = new Set([...REQUIRED_AGENT_SCOPES, ...granted]);
  const eligible = new Set(catalog.items.map(({ id }) => id));
  return request.services.every((id) => retained.has(id) || eligible.has(id))
    ? 'listed'
    : 'unlisted';
}

export function useObservedAccessRequest(scope: string, requestId: string | undefined) {
  const [observed, setObserved] = useState({ scope, requestId });
  if (observed.scope !== scope || (requestId !== undefined && observed.requestId !== requestId)) {
    setObserved({ scope, requestId });
    return requestId;
  }
  return observed.requestId;
}
