import { useCallback, useMemo, useState } from 'react';
import { routePath, type AppRoute } from '../routing/routes';
import type { ResourceViewsClient } from './client';
import { scopeValue } from './scope';
import { useEffectiveResourceAccess } from '../data/resourceAccess';
import { readAccessObservation } from '../auth/accessPolicy';
import type { AccessObservation } from '../auth/accessGate';

/** Reloads derive resource scope from current authority, never from browser storage. */
export function useConsoleScope(
  client: ResourceViewsClient | undefined,
  viewer: string,
  route: AppRoute,
  visible = true,
) {
  const context = useMemo(() => ({ client, viewer }), [client, viewer]);
  const path = routePath(route);
  const inventory =
    route.kind === 'inventory' ? scopeValue(route.organization, route.shared) : undefined;
  const targetKind =
    route.kind === 'agent' || route.kind === 'workspace' || route.kind === 'sandbox'
      ? route.kind
      : undefined;
  const targetId =
    route.kind === 'agent'
      ? route.agentId
      : route.kind === 'workspace'
        ? route.workspaceId
        : route.kind === 'sandbox'
          ? route.sandboxId
          : undefined;
  const [selection, setSelection] = useState({
    context,
    path,
    value: inventory ?? '',
    explicit: false,
  });
  if (selection.context !== context || selection.path !== path) {
    setSelection({
      context,
      path,
      value: inventory ?? (selection.context === context ? selection.value : ''),
      explicit: false,
    });
  }
  const current = useEffectiveResourceAccess(
    client,
    targetKind,
    targetId,
    visible && (targetKind === 'agent' || !selection.explicit),
  );
  const access = current.state.status === 'ready' ? current.state.value : undefined;
  const owner = access?.capabilities.includes('view_details') ? access.owner : undefined;
  const resolved =
    owner?.kind === 'organization'
      ? scopeValue(owner.organization_id)
      : owner?.kind === 'person'
        ? owner.is_current_person
          ? ''
          : 'shared'
        : undefined;
  if (
    resolved !== undefined &&
    selection.context === context &&
    selection.path === path &&
    !selection.explicit &&
    selection.value !== resolved
  )
    setSelection({ ...selection, value: resolved });
  const select = useCallback(
    (value: string) => setSelection({ context, path, value, explicit: true }),
    [context, path],
  );
  let scopeAccess: AccessObservation = readAccessObservation(current.state, current.refreshing);
  if (client === undefined || targetKind === undefined || selection.explicit)
    scopeAccess = { kind: 'granted' };
  else if (scopeAccess.kind === 'granted') {
    if (access?.capabilities.includes('view_details') !== true)
      scopeAccess = { kind: 'refused', status: 403 };
    else if (
      resolved === undefined ||
      (current.state.status === 'ready' && current.state.refreshError !== undefined)
    )
      scopeAccess = { kind: 'failed' };
  }
  return {
    value: !selection.explicit && resolved !== undefined ? resolved : selection.value,
    select,
    scopeAccess,
    ready: scopeAccess.kind === 'granted' && scopeAccess.canAct !== false,
    agentAuthority: client && targetKind === 'agent' ? current : undefined,
  };
}
