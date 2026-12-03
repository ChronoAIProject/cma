import { useMemo, useState } from 'react';
import {
  readTriggerCreate,
  retainTriggerCreate,
  type TriggerSavePlan,
} from '../state/triggerCreateRecovery';
import type { PublisherOperation } from '../state/publisherCommands';
import type { TriggerPublisherClient } from './client';
import type { WizardProgress, WizardResult } from './PublisherCommandScope';
import { prepareWizardSave } from './saveDraft';

function createOperation(
  client: TriggerPublisherClient,
  retained: NonNullable<ReturnType<typeof readTriggerCreate>>,
): PublisherOperation<WizardResult, WizardProgress> {
  const save = prepareWizardSave(client, undefined, retained.plan);
  return async (options, report) => {
    retained.assertCurrent();
    return save(options, report);
  };
}

export function useTriggerCreateRecovery(
  owner: string,
  isNew: boolean,
  client: TriggerPublisherClient,
) {
  const initial = useMemo(() => {
    if (!isNew) return undefined;
    try {
      return readTriggerCreate(owner);
    } catch {
      console.warn('Could not read Trigger creation recovery from tab storage.');
      return undefined;
    }
  }, [owner, isNew]);
  const [settled, setSettled] = useState<typeof initial>();
  const retained = settled === initial ? undefined : initial;

  return {
    plan: retained?.plan,
    restored: retained && {
      key: retained.key,
      operation: createOperation(client, retained),
      settle: () => {
        retained.settle();
        setSettled(retained);
      },
    },
    prepare: (key: string, plan: TriggerSavePlan) => {
      const request = retainTriggerCreate(owner, key, plan);
      return {
        operation: createOperation(client, request),
        settle: request.settle,
      };
    },
  };
}
