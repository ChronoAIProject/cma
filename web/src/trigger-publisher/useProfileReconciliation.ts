import { useEffect, type Dispatch, type SetStateAction } from 'react';
import type { TriggerContent } from '@cma/client';
import type { TriggerPublisherClient } from './client';
import type { SelectedProfiles } from './model';

export function useProfileReconciliation(
  client: TriggerPublisherClient,
  target: TriggerContent['target'],
  profileReload: number,
  profilesKey: string,
  setProfiles: Dispatch<SetStateAction<SelectedProfiles>>,
  setProfileErrors: Dispatch<SetStateAction<Record<string, string>>>,
  setProfilesKey: Dispatch<SetStateAction<string>>,
) {
  const targetsKey = JSON.stringify(target);
  const profileRequestKey = `${targetsKey}:${String(profileReload)}`;
  const profileBusy = target.inline === undefined && profilesKey !== profileRequestKey;
  useEffect(() => {
    const request = new AbortController();
    const target = JSON.parse(targetsKey) as TriggerContent['target'];
    if (target.inline !== undefined) {
      queueMicrotask(() => {
        if (request.signal.aborted) return;
        setProfiles({});
        setProfileErrors({});
        setProfilesKey(profileRequestKey);
      });
      return () => request.abort();
    }
    void Promise.all(
      (['sandbox', 'workspace', 'agent'] as const).map(async (kind) => {
        const reference = target[`${kind}_profile`];
        if (reference.id === '') return { kind };
        try {
          return {
            kind,
            profile: await client.readProfile(kind, reference, { signal: request.signal }),
          };
        } catch {
          return {
            kind,
            error: 'This pinned profile revision could not be loaded. Choose it again or retry.',
          };
        }
      }),
    ).then((results) => {
      if (request.signal.aborted) return;
      const next: SelectedProfiles = {};
      const failures: Record<string, string> = {};
      for (const result of results) {
        if ('profile' in result && result.profile !== undefined) next[result.kind] = result.profile;
        if ('error' in result && result.error !== undefined)
          failures[`target.${result.kind}_profile`] = result.error;
      }
      setProfiles(next);
      setProfileErrors(failures);
      setProfilesKey(profileRequestKey);
    });
    return () => request.abort();
  }, [client, targetsKey, profileRequestKey, setProfiles, setProfileErrors, setProfilesKey]);
  return profileBusy;
}
