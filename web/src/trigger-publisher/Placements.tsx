import { focusElement } from '../ui/focus/focusElement';
import { Presence } from '../ui/Presence';
import { useEffect, useRef, useState } from 'react';
import type { TriggerDocument, TriggerPlacement } from '@cma/client';
import type { CommandOptions } from '../api/client';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { FormField } from '../ui/forms/FormField';
import { fieldState } from '../ui/forms/fieldBinding';
import { InlineConfirm } from '../ui/InlineConfirm';
import { IconPlusOutline16, IconTrashOutline16 } from '../ui/icons';
import type { TriggerPublisherClient } from './client';
import {
  appendSource,
  emptySourceDraft,
  hasSourceDraft,
  validateSourceDraft,
  type SourceDraft,
  type SourceError,
} from './sourceDraft';
import { usePublisherCommand } from './transaction';
import { usePublisherCommandScope, type PlacementResult } from './PublisherCommandScope';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';

export function Placements({
  client,
  owner,
  commandKey,
  document,
  sources,
  sourceDraft,
  sourceError,
  onEdit,
  onValidation,
  disabled,
  prepareDraftSave,
  onCreateWithSource,
  onChange,
  onSavedDraft,
  onLock,
  onConflict,
}: {
  readonly client: TriggerPublisherClient;
  readonly owner: string;
  readonly commandKey: string;
  readonly document?: TriggerDocument;
  readonly sources: readonly TriggerPlacement[];
  readonly sourceDraft: SourceDraft;
  readonly sourceError?: SourceError;
  readonly onEdit: (value: SourceDraft) => void;
  readonly onValidation: (error?: SourceError) => void;
  readonly disabled: boolean;
  readonly prepareDraftSave: () => (
    options: CommandOptions,
    progress: (document: TriggerDocument) => void,
  ) => Promise<TriggerDocument>;
  readonly onCreateWithSource?: () => void;
  readonly onChange: (document: TriggerDocument) => void;
  readonly onSavedDraft: (document: TriggerDocument) => void;
  readonly onLock: (locked: boolean) => void;
  readonly onConflict: () => void;
}) {
  const labelInput = useRef<HTMLInputElement>(null);
  const urlInput = useRef<HTMLInputElement>(null);
  const root = useRef<HTMLElement>(null);
  const hasDraft = hasSourceDraft(sourceDraft);
  const { itemRef } = useFocusRecovery({
    rootRef: root,
    keys: hasDraft ? ['discard'] : [],
    fallbackRef: labelInput,
  });
  useEffect(() => {
    if (sourceError !== undefined)
      focusElement((sourceError.field === 'label' ? labelInput : urlInput).current);
  }, [sourceError]);
  const [retiring, setRetiring] = useState<string>();
  const scope = usePublisherCommandScope(owner);
  const command = usePublisherCommand<PlacementResult, TriggerDocument>(
    ({ document: next, added }) => {
      onChange(next);
      if (added) onSavedDraft(next);
      setRetiring(undefined);
    },
    (failure) => {
      if (failure.conflict) onConflict();
    },
    { owner, key: commandKey, intents: scope?.placement, onProgress: onChange },
  );
  useEffect(() => {
    onLock(command.locked);
    return () => onLock(false);
  }, [command.locked, onLock]);
  const locked = disabled || command.locked;
  const add = () => {
    const error = validateSourceDraft(sourceDraft, sources.length);
    onValidation(error);
    if (error !== undefined) return;
    if (onCreateWithSource) {
      onCreateWithSource();
      return;
    }
    const saveDraft = prepareDraftSave();
    const source = { ...sourceDraft };
    void command.submit(async (options, report) => {
      const saved = await saveDraft(
        { ...options, idempotencyKey: `${options.idempotencyKey}:draft` },
        report,
      );
      options.signal?.throwIfAborted();
      const next = await appendSource(client, saved, source, options);
      return { document: next, added: true };
    });
  };
  const retire = (placementId: string) => {
    if (document === undefined) return;
    void command.submit(async (options) => {
      const retired = await client.triggers.retirePlacement(document.id, placementId, options);
      return {
        document: {
          ...document,
          placements: document.placements.map((placement) =>
            placement.id === placementId ? retired : placement,
          ),
        },
      };
    });
  };
  return (
    <section ref={root} aria-label="Source URLs">
      <ul className="trigger-placements">
        {sources.map((placement) => (
          <li key={placement.id}>
            <div>
              <strong>{placement.label || 'Unlabeled placement'}</strong>
              <p>{placement.source_url}</p>
              <span className="trigger-caption">{placement.id}</span>
            </div>
            {retiring === placement.id ? (
              <InlineConfirm
                question={`Remove ${placement.label || placement.source_url}? Existing launch records remain.`}
                confirmLabel="Remove placement"
                busy={locked}
                cancelDisabled={command.locked}
                onCancel={() => setRetiring(undefined)}
                onConfirm={() => retire(placement.id)}
              />
            ) : (
              <Button
                variant="ghost"
                size="sm"
                icon={<IconTrashOutline16 />}
                aria-label={`Remove ${placement.label || placement.source_url}`}
                title="Remove placement"
                disabled={locked}
                onClick={() => setRetiring(placement.id)}
              />
            )}
          </li>
        ))}
      </ul>
      {sources.length === 0 ? <p>No source URLs</p> : null}
      <div className="trigger-field-pair">
        {(
          [
            ['label', 'placement-label', 'Source label', labelInput, undefined],
            ['source_url', 'placement-source', 'Source URL', urlInput, 'url'],
          ] as const
        ).map(([field, id, label, input, inputMode]) => {
          const value = sourceDraft[field];
          return (
            <FormField
              key={field}
              id={id}
              label={label}
              className="trigger-field"
              errorClassName="trigger-error"
              announceError
              revision={value}
              state={fieldState(
                value,
                sourceError?.field === field ? sourceError.message : undefined,
              )}
            >
              {(binding) => (
                <Input
                  {...binding}
                  ref={(node) => {
                    binding.ref(node);
                    input.current = node;
                  }}
                  inputMode={inputMode}
                  value={value}
                  disabled={locked}
                  onChange={(event) => onEdit({ ...sourceDraft, [field]: event.target.value })}
                />
              )}
            </FormField>
          );
        })}
      </div>
      <div className="trigger-inline-actions">
        <Button
          variant="outline"
          size="sm"
          icon={<IconPlusOutline16 />}
          disabled={locked || sources.length >= 32}
          onClick={add}
        >
          Add source URL
        </Button>
        {hasDraft ? (
          <Button
            ref={itemRef('discard')}
            variant="outline"
            size="sm"
            disabled={locked}
            onClick={() => onEdit(emptySourceDraft)}
          >
            Discard pending source
          </Button>
        ) : null}
      </div>
      <Presence>
        {command.failure === undefined || command.failure.conflict ? null : (
          <Alert
            tone="error"
            actions={
              command.failure.uncertain ? (
                <Button
                  variant="outline"
                  size="sm"
                  disabled={command.pending}
                  onClick={command.retry}
                >
                  Retry original request
                </Button>
              ) : undefined
            }
          >
            {command.failure.message}
          </Alert>
        )}
      </Presence>
      <p className="trigger-caption">
        Source URLs provide attribution. They do not authenticate visitors or grant access to the
        publisher's resources.
      </p>
    </section>
  );
}
