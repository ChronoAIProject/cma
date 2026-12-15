import { focusElement } from '../ui/focus/focusElement';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Presence } from '../ui/Presence';
import { useEffect, useLayoutEffect, useRef, useState, type SetStateAction } from 'react';
import type { ProfileKind, TriggerContent, TriggerDocument } from '@cma/client';
import { useCmaClient } from '../api/context';
import { checkCreateAccount } from '../auth/createAccount';
import { Form } from '../ui/Form';
import { useWizardForm } from './wizardForm';
import { WizardActions } from './WizardActions';
import { useProfileReconciliation } from './useProfileReconciliation';
import { setFormIssues } from '../ui/forms/structuredResolver';
import { Button } from '../ui/Button';
import { InlineConfirm } from '../ui/InlineConfirm';
import { IconRefreshOutline16 } from '../ui/icons';
import type { PublisherProfileChoice, TriggerPublisherClient } from './client';
import { PresentationStep, ReuseStep, TargetStep } from './ContentSteps';
import { Placements } from './Placements';
import { PublishReview } from './PublishReview';
import {
  activeSources,
  emptySourceDraft,
  hasSourceDraft,
  validateSourceDraft,
  type SourceDraft,
  type SourceError,
} from './sourceDraft';
import { STEP_NAMES, validateStep, type SelectedProfiles } from './model';
import { usePublisherCommand } from './transaction';
import {
  usePublisherCommandScope,
  type WizardProgress,
  type WizardResult,
} from './PublisherCommandScope';
import { prepareTriggerDraftSave, prepareWizardSave } from './saveDraft';
import { useTriggerCreateRecovery } from './useTriggerCreateRecovery';
import type { TriggerCreateBinding, TriggerSavePlan } from '../state/triggerCreateRecovery';

export function TriggerWizard({
  client,
  owner,
  commandKey = 'new',
  document,
  binding,
  initialStep = 0,
  onChange,
  onPublished,
  onLock,
  onSaved,
  registerDiscard,
}: {
  readonly client: TriggerPublisherClient;
  readonly owner: string;
  readonly commandKey?: string;
  readonly document?: TriggerDocument;
  readonly binding?: TriggerCreateBinding;
  readonly initialStep?: number;
  readonly onChange: (document: TriggerDocument) => void;
  readonly onPublished: (document: TriggerDocument) => void;
  readonly onLock: (locked: boolean) => void;
  readonly onSaved: (document: TriggerDocument, step: number) => void;
  readonly registerDiscard?: (discard: (() => void) | undefined) => void;
}) {
  const commandScope = usePublisherCommandScope(owner);
  const { readCreateAccount } = useCmaClient();
  const checkAccount = (signal?: AbortSignal) =>
    checkCreateAccount(readCreateAccount, owner, signal);
  const recovery = useTriggerCreateRecovery(owner, commandKey === 'new', client, checkAccount);
  const [step, setStep] = useState(() =>
    commandScope?.placement.read(commandKey) ? 3 : (recovery.plan?.step ?? initialStep),
  );
  const [profiles, setProfiles] = useState<SelectedProfiles>({});
  const [reconciling, setReconciling] = useState(false);
  const [profilesKey, setProfilesKey] = useState('');
  const [profileErrors, setProfileErrors] = useState<Record<string, string>>({});
  const [confirmed, setConfirmed] = useState(false);
  const [placementLocked, setPlacementLocked] = useState(
    () => commandScope?.placement.read(commandKey) !== undefined,
  );
  const [placementConflict, setPlacementConflict] = useState(false);
  const [reloadConfirm, setReloadConfirm] = useState(false);
  const [retiring, setRetiring] = useState(false);
  const [notice, setNotice] = useState('');
  const [profileReload, setProfileReload] = useState(0);
  const heading = useRef<HTMLHeadingElement>(null);
  const wizard = useRef<HTMLElement>(null);
  const sources = activeSources(document);
  const {
    form,
    content,
    sourceDraft,
    errors,
    resetSaved,
    validateCurrentStep,
    updateContent,
    navigationPrompt,
    discardDraft,
  } = useWizardForm(owner, document, profiles, sources.length, recovery.plan, binding);
  useLayoutEffect(() => {
    registerDiscard?.(discardDraft);
    return () => registerDiscard?.(undefined);
  }, [registerDiscard, discardDraft]);
  const sourceError: SourceError | undefined = (['label', 'source_url'] as const).flatMap(
    (field) => {
      const message = form.getFieldState(`source.${field}`, form.formState).error?.message;
      return message ? [{ field, message }] : [];
    },
  )[0];
  const setSourceError = (error?: SourceError) => {
    form.clearErrors('source');
    if (error)
      form.setError(`source.${error.field}`, { type: 'authoring', message: error.message });
  };
  const setSourceDraft = (source: SourceDraft) =>
    form.setValue('source', source, { shouldDirty: true });
  const [invalidAttempt, setInvalidAttempt] = useState(0);
  const command = usePublisherCommand<WizardResult, WizardProgress>(
    (result) => {
      onChange(result.document);
      resetSaved(result.document);
      if (result.sourceAdded) return;
      setConfirmed(false);
      setRetiring(false);
      setNotice(
        result.published
          ? `Revision ${String(result.document.revision_count)} published`
          : result.document.availability === 'retired'
            ? 'Trigger retired'
            : `Draft version ${String(result.document.draft_version)} saved`,
      );
      if (result.published) onPublished(result.document);
      else onSaved(result.document, result.savedStep ?? step);
    },
    (failure) => {
      if (!failure.uncertain && !failure.conflict && failure.field) {
        const mappedField =
          (['sandbox', 'workspace', 'agent'] as const)
            .map((kind) => `target.${kind}_profile`)
            .find((field) => failure.field?.startsWith(field)) ?? failure.field;
        if (!mappedField.startsWith('placements.')) {
          setFormIssues(form, [
            {
              path: [
                'content',
                ...mappedField.split('.').map((part) => (/^\d+$/.test(part) ? Number(part) : part)),
              ],
              code: 'server',
              message: failure.message,
            },
          ]);
        }
      }
      if (failure.field?.startsWith('target.')) setStep(0);
      if (
        failure.field?.startsWith('presentation.') ||
        failure.field?.startsWith('quick_messages') ||
        failure.field === 'first_message'
      )
        setStep(2);
      if (
        !failure.uncertain &&
        (failure.field === 'placements.label' || failure.field === 'placements.source_url')
      ) {
        setSourceError({
          field: failure.field === 'placements.label' ? 'label' : 'source_url',
          message: failure.message,
        });
        setStep(3);
      }
    },
    {
      owner,
      key: commandKey,
      intents: commandScope?.wizard,
      restored: recovery.restored,
      onSettled: recovery.settled,
      onProgress: ({ document: saved, sourceSaved }) => {
        onChange(saved);
        if (sourceSaved) setSourceDraft(emptySourceDraft);
      },
    },
  );
  useEffect(() => {
    onLock(command.hasIntent || placementLocked);
    return () => onLock(false);
  }, [command.hasIntent, placementLocked, onLock]);
  const profileBusy =
    useProfileReconciliation(
      client,
      content.target,
      profileReload,
      profilesKey,
      setProfiles,
      setProfileErrors,
      setProfilesKey,
    ) || reconciling;
  useLayoutEffect(() => {
    focusElement(heading.current);
  }, [step]);
  useEffect(() => {
    if (command.pending || placementLocked) focusElement(heading.current);
  }, [command.pending, placementLocked]);
  const fieldFailure =
    command.failure?.field && !command.failure.uncertain && !command.failure.conflict
      ? command.failure
      : undefined;
  useEffect(() => {
    if (invalidAttempt > 0 || fieldFailure) {
      focusElement(
        wizard.current?.querySelector<HTMLElement>('[aria-invalid="true"]:not(:disabled)'),
      );
    }
  }, [step, invalidAttempt, fieldFailure]);
  const update = (next: SetStateAction<TriggerContent>) => {
    updateContent(next);
    if (fieldFailure) command.clearFailure();
    setConfirmed(false);
    setNotice('');
  };
  const editSource = (source: SourceDraft) => {
    setSourceDraft(source);
    setSourceError(undefined);
    setConfirmed(false);
  };
  const select = (kind: ProfileKind, choice: PublisherProfileChoice) =>
    update({
      ...content,
      target: {
        ...content.target,
        [`${kind}_profile`]: { id: choice.id, revision: choice.revision },
      },
    });
  const allErrors = {
    ...validateStep(0, content, profiles),
    ...validateStep(2, content, profiles),
  };
  const locked = command.locked || placementLocked || profileBusy;
  const unavailable = document?.availability === 'retired';
  const checkSource = () => {
    const error = hasSourceDraft(sourceDraft)
      ? validateSourceDraft(sourceDraft, sources.length)
      : undefined;
    setSourceError(error);
    return error === undefined;
  };
  const save = (publish: boolean) => {
    if (locked || unavailable || (publish && !confirmed)) return;
    void form.handleSubmit(
      (values) => submit({ ...values, action: publish ? 'publish' : 'save', step }),
      () => {
        if (Object.keys(validateStep(0, content, profiles)).length > 0) setStep(0);
        else if (Object.keys(validateStep(2, content, profiles)).length > 0) setStep(2);
        else if (!checkSource()) setStep(3);
        setInvalidAttempt((value) => value + 1);
      },
    )();
  };
  const submit = (plan: TriggerSavePlan) => {
    if (document === undefined) void command.submitRetained((key) => recovery.prepare(key, plan));
    else void command.submit(prepareWizardSave(client, document, plan, checkAccount));
  };
  const reload = async () => {
    if (document === undefined || locked) return;
    setReconciling(true);
    try {
      const current = await client.triggers.read(document.id);
      onChange(current);
      resetSaved(current);
      form.clearErrors('content');
      form.clearErrors('root.validation');
      setConfirmed(false);
      setReloadConfirm(false);
      setPlacementConflict(false);
      setSourceDraft(emptySourceDraft);
      setSourceError(undefined);
      setNotice('');
      command.clearFailure();
      setProfileReload((value) => value + 1);
    } catch {
      setNotice('The current draft could not be loaded. Your changes are still here.');
    } finally {
      setReconciling(false);
    }
  };
  const fieldErrors = { ...errors, ...profileErrors };
  const rootError = form.formState.errors.root?.validation?.message;
  const revision = (document?.revision_count ?? 0) + 1;
  const conflict = command.failure?.conflict === true || placementConflict;
  const advance = () => {
    if (locked || unavailable) return;
    if (!validateCurrentStep(step)) {
      setInvalidAttempt((value) => value + 1);
      return;
    }
    setStep((value) => value + 1);
  };
  return (
    <section className="trigger-wizard" aria-labelledby="trigger-step-heading" ref={wizard}>
      <Form
        noValidate
        invalidSubmit={invalidAttempt}
        onSubmit={(event) => {
          event.preventDefault();
          if (step < 4) advance();
          else if (!conflict) save(true);
        }}
      >
        <ol className="trigger-steps" aria-label="Publishing steps">
          {STEP_NAMES.map((name, index) => {
            const current = step === index;
            return (
              <li key={name} aria-current={current ? 'step' : undefined}>
                <span className="trigger-steps__number">{index + 1}</span>
                {name}
                {current ? <span className="sr-only"> (current step)</span> : null}
              </li>
            );
          })}
        </ol>
        <h2 id="trigger-step-heading" ref={heading} tabIndex={-1}>
          {STEP_NAMES[step]}
        </h2>
        {unavailable ? (
          <p className="trigger-result">
            This Trigger is retired. Existing launch records remain available.
          </p>
        ) : null}
        {step === 0 ? (
          <>
            <TargetStep
              client={client}
              value={content}
              profiles={profiles}
              errors={fieldErrors}
              disabled={locked || unavailable}
              onChange={update}
              onSelect={select}
            />
            {Object.keys(profileErrors).length === 0 ? null : (
              <div className="trigger-inline-actions">
                <Button
                  variant="outline"
                  size="sm"
                  icon={<IconRefreshOutline16 />}
                  disabled={locked}
                  onClick={() => setProfileReload((value) => value + 1)}
                >
                  Retry profile revisions
                </Button>
              </div>
            )}
          </>
        ) : null}
        {step === 1 ? (
          <ReuseStep
            value={content.reuse}
            disabled={locked || unavailable}
            onChange={(reuse) => update({ ...content, reuse })}
          />
        ) : null}
        {step === 2 ? (
          <PresentationStep
            key={profileReload}
            value={content}
            errors={fieldErrors}
            disabled={locked || unavailable}
            onChange={update}
          />
        ) : null}
        {step === 3 ? (
          <Placements
            key={profileReload}
            client={client}
            owner={owner}
            commandKey={commandKey}
            document={document}
            sources={sources}
            sourceDraft={sourceDraft}
            sourceError={sourceError}
            onEdit={editSource}
            onValidation={setSourceError}
            disabled={
              command.locked ||
              conflict ||
              profileBusy ||
              unavailable ||
              Object.keys(allErrors).length > 0
            }
            prepareDraftSave={() =>
              prepareTriggerDraftSave(client, document, form.getValues('content'), checkAccount)
            }
            onCreateWithSource={
              document === undefined
                ? () => submit({ ...form.getValues(), action: 'add-source', step })
                : undefined
            }
            onChange={onChange}
            onSavedDraft={resetSaved}
            onLock={setPlacementLocked}
            onConflict={() => setPlacementConflict(true)}
          />
        ) : null}
        {step === 4 ? (
          <PublishReview
            content={content}
            profiles={profiles}
            sources={sources}
            sourceDraft={sourceDraft}
            revision={revision}
            confirmed={confirmed}
            disabled={locked || unavailable}
            onConfirm={setConfirmed}
          />
        ) : null}
        {rootError && (
          <p className="trigger-error" role="alert">
            {rootError}
          </p>
        )}
        <Presence>
          {command.failure === undefined && !placementConflict ? null : (
            <div className="trigger-failure" role="alert">
              <p>
                {command.failure?.message ??
                  'The saved draft changed. Your changes are still here.'}
              </p>
              {command.failure?.uncertain ? (
                <div className="trigger-inline-actions">
                  <Button
                    variant="outline"
                    size="sm"
                    disabled={command.pending}
                    onClick={command.retry}
                  >
                    Retry original request
                  </Button>
                </div>
              ) : null}
              {conflict ? (
                reloadConfirm ? (
                  <InlineConfirm
                    question="Replace your unsaved changes with the current saved draft?"
                    confirmLabel="Load current draft"
                    busy={locked}
                    onConfirm={() => void reload()}
                    onCancel={() => setReloadConfirm(false)}
                  />
                ) : (
                  <div className="trigger-inline-actions">
                    <Button
                      variant="outline"
                      size="sm"
                      disabled={locked}
                      onClick={() => setReloadConfirm(true)}
                    >
                      Load current draft
                    </Button>
                  </div>
                )
              ) : null}
            </div>
          )}
        </Presence>
        <Presence>
          {notice || command.pending || profileBusy ? (
            <AsyncStatus as="p" live="polite" className="trigger-notice">
              {notice ||
                (command.pending
                  ? 'Saving Trigger'
                  : profileBusy
                    ? 'Loading profile revisions'
                    : '')}
            </AsyncStatus>
          ) : null}
        </Presence>
        <WizardActions
          step={step}
          locked={locked}
          unavailable={unavailable}
          conflict={conflict}
          confirmed={confirmed}
          revision={revision}
          document={document}
          retiring={retiring}
          pending={command.locked}
          onBack={() => {
            setStep((value) => value - 1);
            form.clearErrors();
            setConfirmed(false);
          }}
          onSave={() => save(false)}
          onRetiring={setRetiring}
          onRetire={() => {
            if (!document) return;
            void command.submit(async (options) => ({
              document: await client.triggers.retire(document.id, options),
              published: false,
            }));
          }}
        />
      </Form>
      {navigationPrompt}
    </section>
  );
}
