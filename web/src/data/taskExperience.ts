import { onlineManager } from '@tanstack/react-query';
import { useEffect, useMemo, useSyncExternalStore } from 'react';
import type { TaskExperienceCapabilities } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import { resourceScopeId, useResourceAuthority } from './resourceQuery';
import { subscribeToPageFocus } from './pageFocus';
import { useScheduledRead } from './readScheduler';

const disabled: TaskExperienceCapabilities = {
  task_home_admission: false,
  suggested_followup_admission: false,
  desktop_enable: false,
  browser_takeover: false,
  replay_presentation: false,
};

const online = () => onlineManager.isOnline();
const subscribeOnline = (notify: () => void) => onlineManager.subscribe(notify);

export function useTaskExperience(
  client: CmaWebClient,
  accountId?: string,
  { requireFreshAdmission = false }: { requireFreshAdmission?: boolean } = {},
) {
  const authority = useResourceAuthority();
  const connected = useSyncExternalStore(subscribeOnline, online, online);
  const reader = client.taskExperience;
  const supported = Boolean(
    accountId && reader && (authority.subject === undefined || authority.subject === accountId),
  );
  const enabled = supported && connected && authority.enabled;
  const { observation, refresh } = useScheduledRead({
    identity: [
      accountId ?? null,
      authority.epoch,
      'manager',
      'account',
      accountId ?? '',
      'task-experience',
      resourceScopeId(reader),
    ],
    resourceClass: 'facts',
    activity: 'idle',
    enabled,
    forgetOnDispose: true,
    read: async (signal) => {
      if (!reader) throw new Error('Task capability reader unavailable.');
      const result = await reader.read({ signal });
      return { value: result.account_id === accountId ? result.capabilities : undefined };
    },
  });
  useEffect(() => {
    if (enabled && authority.session === undefined)
      return subscribeToPageFocus((focused) => {
        if (focused) refresh('foreground');
      });
  }, [authority.session, enabled, refresh]);
  const checking =
    observation.kind === 'pending' ||
    (requireFreshAdmission && observation.kind === 'ready' && observation.refreshing);
  const result = enabled && observation.kind === 'ready' ? observation.result.value : undefined;
  const settled = connected && authority.enabled && (!supported || !checking);
  const confirmed = result !== undefined && !checking;
  return useMemo(
    () => ({
      ...(result ?? disabled),
      task_home_admission: confirmed && result.task_home_admission,
      settled,
      confirmed,
    }),
    [result, settled, confirmed],
  );
}
