import { useEffect, type Dispatch, type SetStateAction } from 'react';
import { usePublisherRead } from '../data/publisherReads';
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
  const { data } = usePublisherRead(
    client,
    ['pinned-profiles', targetsKey, profileReload],
    async (signal) => {
      if (target.inline !== undefined) return { profiles: {}, failures: {} };
      const results = await Promise.all(
        (['sandbox', 'workspace', 'agent'] as const).map(async (kind) => {
          const reference = target[`${kind}_profile`];
          if (reference.id === '') return { kind };
          try {
            return { kind, profile: await client.readProfile(kind, reference, { signal }) };
          } catch {
            signal.throwIfAborted();
            return {
              kind,
              error: 'This pinned profile revision could not be loaded. Choose it again or retry.',
            };
          }
        }),
      );
      const profiles: SelectedProfiles = {};
      const failures: Record<string, string> = {};
      for (const result of results) {
        if ('profile' in result && result.profile !== undefined)
          profiles[result.kind] = result.profile;
        if ('error' in result && result.error !== undefined)
          failures[`target.${result.kind}_profile`] = result.error;
      }
      return { profiles, failures };
    },
  );
  useEffect(() => {
    if (!data) return;
    setProfiles(data.profiles);
    setProfileErrors(data.failures);
    setProfilesKey(profileRequestKey);
  }, [data, profileRequestKey, setProfiles, setProfileErrors, setProfilesKey]);
  return profileBusy;
}
