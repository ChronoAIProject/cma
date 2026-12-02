import type { EventWorkerProfileInput, EventWorkerProfiles } from '@cma/client';
import type { CreationClient } from '../../create/client';
import { kinds, workerDraft } from '../../profiles/event-workers/Editor.validation';
import { useProfileRead } from '../profileReads';
import { resourceScopeId } from '../resourceQuery';

export function useWorkerEditorRead(
  client: Pick<EventWorkerProfiles, 'get'>,
  profiles: CreationClient,
  profileId: string,
  viewerId: string,
  reload: number,
  retainedBody: () => EventWorkerProfileInput | undefined,
) {
  return useProfileRead(
    viewerId,
    client,
    ['worker-editor', profileId, reload, resourceScopeId(profiles)],
    async (signal) => {
      const record = await client.get(profileId, { signal });
      signal.throwIfAborted();
      if (record.id !== profileId) throw new Error('Worker profile identity mismatch.');
      const source = retainedBody() ?? record.source;
      const choices = await Promise.allSettled(
        kinds.map(async (kind) => {
          const reference = source[`${kind}_profile`];
          const choice = await profiles.readProfile(
            kind,
            { ...reference, name: kind, source: 'own' },
            { signal },
          );
          return [kind, choice] as const;
        }),
      );
      signal.throwIfAborted();
      const draft = workerDraft(source);
      for (const choice of choices) {
        if (choice.status === 'fulfilled') {
          const [kind, revision] = choice.value;
          draft.policy[kind] = revision;
        }
      }
      return {
        reload,
        record,
        draft,
        missingSources: choices.some((choice) => choice.status === 'rejected'),
      };
    },
    profileId !== 'new',
  );
}
