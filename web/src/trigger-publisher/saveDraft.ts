import type { TriggerContent, TriggerDocument } from '@cma/client';
import type { CommandOptions } from '../api/client';
import type { TriggerPublisherClient } from './client';
import type { PublisherOperation } from '../state/publisherCommands';
import type { TriggerSavePlan } from '../state/triggerCreateRecovery';
import type { WizardProgress, WizardResult } from './PublisherCommandScope';
import { appendSource, hasSourceDraft } from './sourceDraft';

export function prepareTriggerDraftSave(
  client: TriggerPublisherClient,
  document: TriggerDocument | undefined,
  content: TriggerContent,
  checkAccount: (signal?: AbortSignal) => Promise<void>,
) {
  const body = structuredClone(content);
  const save = async (options: CommandOptions) => {
    if (document === undefined) {
      await checkAccount(options.signal);
      options.signal?.throwIfAborted();
      return client.triggers.create({ content: body }, options);
    }
    if (JSON.stringify(document.draft) === JSON.stringify(body)) return document;
    return client.triggers.save(
      document.id,
      { content: body, draft_version: document.draft_version },
      options,
    );
  };
  let saved: TriggerDocument | undefined;
  return async (options: CommandOptions) => {
    if (saved !== undefined) return saved;
    const next = await save(options);
    options.signal?.throwIfAborted();
    saved = next;
    return saved;
  };
}

export function prepareWizardSave(
  client: TriggerPublisherClient,
  document: TriggerDocument | undefined,
  { content, source, action, step }: TriggerSavePlan,
  checkAccount: (signal?: AbortSignal) => Promise<void>,
  resume?: WizardProgress,
): PublisherOperation<WizardResult, WizardProgress> {
  const saveDraft = prepareTriggerDraftSave(client, document, content, checkAccount);
  const pendingSource = hasSourceDraft(source) ? { ...source } : undefined;
  let savedSource = resume?.sourceSaved ? resume.document : undefined;
  return async (options, report) => {
    const savedDraft =
      resume?.document ??
      (await saveDraft({
        ...options,
        idempotencyKey: `${options.idempotencyKey}:draft`,
      }));
    options.signal?.throwIfAborted();
    if (savedDraft !== document && savedSource === undefined) report({ document: savedDraft });
    // A failed publish can be retried after the source has already been registered.
    if (pendingSource !== undefined && savedSource === undefined) {
      const next = await appendSource(client, savedDraft, pendingSource, options);
      options.signal?.throwIfAborted();
      savedSource = next;
    }
    if (savedSource) report({ document: savedSource, sourceSaved: true });
    const saved = savedSource ?? savedDraft;
    if (action !== 'publish')
      return {
        document: saved,
        published: false,
        savedStep: step,
        sourceAdded: action === 'add-source',
      };
    const revision = await client.triggers.publish(
      saved.id,
      { draft_version: saved.draft_version },
      { ...options, idempotencyKey: `${options.idempotencyKey}:publish` },
    );
    return {
      document: {
        ...saved,
        draft: revision.content,
        public_id: revision.public_id,
        availability: revision.availability,
        revision_count: revision.revision,
      },
      published: true,
    };
  };
}
