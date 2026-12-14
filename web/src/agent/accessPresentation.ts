import { useState } from 'react';
import type { CatalogRead } from '../data/profiles/pickers';
import type { AgentAccessRequest } from './accessRequests';
import { REQUIRED_AGENT_SCOPES } from './requiredScopes';

export interface AccessServiceRow {
  readonly id: string;
  readonly label: string;
  readonly state: 'Requested' | 'Required' | 'Already granted';
}

export function accessServiceRows(
  request: AgentAccessRequest,
  granted: readonly string[],
  catalog: CatalogRead,
): readonly AccessServiceRow[] {
  const required = new Set<string>(REQUIRED_AGENT_SCOPES);
  const names = new Map(
    catalog.kind === 'complete' ? catalog.items.map(({ id, name }) => [id, name]) : [],
  );
  const fixed = new Set([...REQUIRED_AGENT_SCOPES, ...granted]);
  return [
    ...request.services.flatMap((id): AccessServiceRow[] => {
      const label = names.get(id);
      return label && !fixed.has(id) ? [{ id, label, state: 'Requested' }] : [];
    }),
    ...Array.from(fixed, (id): AccessServiceRow => ({
      id,
      label:
        names.get(id) ??
        (id === 'chrono-llm-public'
          ? 'CMA model access'
          : id === 'ornn-api'
            ? 'Ornn'
            : 'Service unavailable'),
      state: required.has(id) ? 'Required' : 'Already granted',
    })),
  ];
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
