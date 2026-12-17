import { useMemo, useState } from 'react';
import {
  readTriggerCreate,
  retainTriggerCreate,
  type TriggerSavePlan,
} from '../state/triggerCreateRecovery';
import type { PublisherRequest } from '../state/publisherCommands';
import type { TriggerPublisherClient } from './client';
import type { WizardProgress, WizardResult } from './PublisherCommandScope';
import { prepareWizardSave } from './saveDraft';
import { emptySourceDraft } from './sourceDraft';

function createRequest(
  client: TriggerPublisherClient,
  retained: NonNullable<ReturnType<typeof readTriggerCreate>>,
  checkAccount: (signal?: AbortSignal) => Promise<void>,
): PublisherRequest<WizardResult, WizardProgress> {
  const save = prepareWizardSave(
    client,
    undefined,
    retained.plan,
    async (signal) => {
      await checkAccount(signal);
      retained.assertCurrent();
    },
    retained.progress,
  );
  let progress = retained.progress;
  return {
    key: retained.key,
    operation: async (options, report) => {
      retained.assertCurrent();
      return save(options, (next) => {
        // Pin confirmed steps before attempting any remaining writes.
        retained.checkpoint(next);
        progress = next;
        report(next);
      });
    },
    settle: (outcome) => {
      // Add source keeps the wizard on its current route even on success.
      const document = 'result' in outcome ? outcome.result.document : progress?.document;
      if (document && ('failure' in outcome || outcome.result.sourceAdded)) {
        retained.bind({
          id: document.id,
          draftVersion: document.draft_version,
          step:
            'failure' in outcome && outcome.failure.field?.startsWith('placements.')
              ? 3
              : retained.plan.step,
        });
      } else retained.settle();
    },
  };
}

export function loadTriggerCreate(owner: string) {
  try {
    return readTriggerCreate(owner);
  } catch {
    console.warn('Could not read Trigger creation recovery from tab storage.');
    return undefined;
  }
}

export function useTriggerCreateRecovery(
  owner: string,
  isNew: boolean,
  client: TriggerPublisherClient,
  checkAccount: (signal?: AbortSignal) => Promise<void>,
) {
  const initial = useMemo(() => (isNew ? loadTriggerCreate(owner) : undefined), [owner, isNew]);
  const [settled, setSettled] = useState<typeof initial>();
  const retained = initial?.binding || settled === initial ? undefined : initial;

  return {
    plan: retained?.progress?.sourceSaved
      ? { ...retained.plan, source: emptySourceDraft }
      : retained?.plan,
    restored: retained && createRequest(client, retained, checkAccount),
    settled: (key: string) => {
      if (initial?.key === key) setSettled(initial);
    },
    prepare: (key: string, plan: TriggerSavePlan) =>
      createRequest(client, retainTriggerCreate(owner, key, plan), checkAccount),
  };
}
