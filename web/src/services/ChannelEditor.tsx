import { channelResponseMatches } from './channelEvidence';
import { useDefaultModel } from './channelForm/defaultModel';
import { useChannelWriteGuard } from './useChannelWriteGuard';
import { HmacCredentialsScope } from './studio/CredentialFields';
import { ValidationMessageScope } from './channelForm/ValidationPath';
import { useChannelDraftGuard } from './channelForm/useChannelDraftGuard';
import {
  clearNewChannelDraft,
  releaseNewChannelDraft,
  writeNewChannelDraft,
  type NewChannelDraft,
} from './channelForm/newChannelDraft';
import { hasInvalidProfile } from './studio/contracts/profile';
import { focusInvalidField } from './studio/StudioFields';
import { ChannelSaveFeedback, type PendingChannelSave } from './channelForm/ChannelSaveFeedback';
import { ValidationError } from './channelForm/ValidationError';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Button } from '../ui/Button';
import { Form } from '../ui/Form';
import { useChannelForm, type ChannelFormValues } from './channelForm/formState';
import { submissionIssue } from './studio/fieldRegistry';
import { prepareChannelSave } from './studio/compile';
import { useChannelSave, useChannelRecoveryCheck } from '../data/services/channels/save';
import { ServiceError, type Denied } from './client';
import { useConnectionFacts } from './studio/ConnectionPanel';
import { NodeFields } from './channelForm/NodeFields';
import { ConsumerPolicyFields, RoutingFields } from './studio/RoutingFields';
import {
  consumerNameError,
  hasInvalidRouting,
  routingLimitErrors,
  selectedConsumer,
} from './studio/contracts/routing';
import {
  channelDraft,
  confirmedDraft,
  object,
  records,
  routingProjection,
  type EditorSection,
  type Fields,
} from './channelForm/model';
import { Wizard } from './studio/Wizard';
import { hasChannelAddress, type Channel } from './channelTypes';
export { hasChannelAddress, type Channel, type ChannelListItem } from './channelTypes';
export type { EditorSection } from './channelForm/model';
export { DeleteChannel } from './DeleteChannel';

export function ChannelEditor({
  channel,
  active = true,
  resumeDraftOnOpen = true,
  writable = true,
  section = { kind: 'channel' },
  ownerSubject = '',
  recoverDraft = false,
  initialDraft,
  renderEditor,
  onPendingChange,
  onCancel,
  createHeader,
  onDone,
  denied,
}: {
  readonly channel?: Channel;
  readonly active?: boolean;
  readonly resumeDraftOnOpen?: boolean;
  readonly writable?: boolean;
  readonly section?: EditorSection;
  readonly ownerSubject?: string;
  readonly recoverDraft?: boolean;
  readonly initialDraft?: NewChannelDraft;
  /** The inspector wraps the fields while the navigation prompt stays outside it. */
  readonly renderEditor?: (editor: ReactNode) => ReactNode;
  readonly onPendingChange?: (pending: boolean) => void;
  readonly onCancel?: () => void;
  readonly createHeader?: ReactNode;
  readonly onDone: (channel?: Channel) => void;
  readonly denied: Denied;
}) {
  const editor = useRef<HTMLDivElement>(null);
  const [baseline, setBaseline] = useState(channel);
  const channelForm = useChannelForm(channel, ownerSubject, initialDraft);
  const { form, draft, routing, credentials } = channelForm;
  const save = useChannelSave();
  const recoveryCheck = useChannelRecoveryCheck();
  const activeRequest = useRef(false);
  const [pending, setPending] = useState<PendingChannelSave>();
  const [error, setError] = useState<string>();
  const [notice, setNotice] = useState<string>();
  const [savedProducer, setSavedProducer] = useState<{ index: number; version: number }>();
  const [busy, setBusy] = useState(false);
  const create = !baseline;
  const facts = useConnectionFacts(
    draft,
    active && (create || section.kind === 'producer'),
    denied,
    create,
  );
  const canWrite = useChannelWriteGuard(create || writable);
  const canEdit = useChannelWriteGuard(active && (create || writable));
  const isMounted = useChannelWriteGuard(true);
  const { profile, provider } = draft;
  const model = object(object(profile).model);
  const defaultModel = useDefaultModel(
    active &&
      create &&
      !initialDraft &&
      !pending &&
      object(provider).slug === 'cma_codex' &&
      object(object(provider).target).type !== 'existing_agent' &&
      model.access === 'managed' &&
      model.model === undefined,
    ownerSubject,
    (value) => {
      const current = form.getValues();
      const currentProfile = object(current.draft.profile);
      const currentModel = object(currentProfile.model);
      if (activeRequest.current || currentModel.model !== undefined) return;
      const next = {
        ...current.draft,
        profile: { ...currentProfile, model: { ...currentModel, model: value } },
      };
      if (channelForm.isDirty) channelForm.edit('draft', next);
      else form.reset({ ...current, draft: next });
      if (recoverDraft && channelForm.isDirty)
        writeNewChannelDraft(
          ownerSubject,
          next,
          initialDraft?.privateFields === true || Object.keys(credentials).length > 0,
        );
    },
  );
  const navigation = useChannelDraftGuard(
    (active || !create) && (channelForm.isDirty || pending !== undefined),
    pending !== undefined,
    active && resumeDraftOnOpen,
  );
  useEffect(() => {
    onPendingChange?.(pending !== undefined);
  }, [onPendingChange, pending]);
  function editDraft(next: Fields) {
    if (!canEdit() || pending || activeRequest.current) return;
    navigation.protect();
    setSavedProducer(undefined);
    channelForm.edit('draft', next);
    if (create && recoverDraft)
      writeNewChannelDraft(
        ownerSubject,
        next,
        initialDraft?.privateFields === true || Object.keys(credentials).length > 0,
      );
  }
  function editCredentials(next: Fields) {
    if (!canEdit() || pending || activeRequest.current) return;
    navigation.protect();
    channelForm.edit('credentials', next);
    if (create && recoverDraft) writeNewChannelDraft(ownerSubject, draft, true);
  }
  function editRouting(next: Fields | ((current: Fields) => Fields)) {
    if (!canEdit() || pending || activeRequest.current) return;
    navigation.protect();
    channelForm.edit(
      'routing',
      typeof next === 'function' ? next(form.getValues('routing')) : next,
    );
  }
  const additional = section.kind === 'consumer' && section.id !== 'default';
  const { consumer: activeConsumer, path: activeConsumerPath } = selectedConsumer(routing, section);
  const invalidProfile = section.kind === 'consumer' && hasInvalidProfile(object(profile), false);
  const limitErrors = routingLimitErrors(routing);
  const invalidRouting =
    section.kind === 'channel'
      ? Object.values(limitErrors).some(Boolean) || hasInvalidRouting(routing)
      : section.kind === 'consumer' &&
        (!activeConsumer || Boolean(consumerNameError(activeConsumer.name)));
  async function send(request: PendingChannelSave) {
    if (!canEdit() || activeRequest.current) return;
    navigation.protect();
    activeRequest.current = true;
    setBusy(true);
    setError(undefined);
    channelForm.reportStudioIssues([]);
    setNotice(undefined);
    setSavedProducer(undefined);
    try {
      const value = await save.run(
        { path: request.path, method: request.method, body: request.body },
        request.key,
      );
      if (!canWrite()) return;
      if (baseline && (!hasChannelAddress(value) || !channelResponseMatches(baseline, value)))
        throw new Error(
          'The saved channel identity or version could not be confirmed. Keep the original request and refresh.',
        );
      setPending(undefined);
      if (create && recoverDraft) clearNewChannelDraft(ownerSubject, request.record);
      if (hasChannelAddress(value)) {
        setBaseline(value);
        if (request.section.kind === 'producer')
          setSavedProducer({ index: request.section.index, version: value.version });
        if (request.kind === 'channel') {
          channelForm.confirm(
            (current) => ({
              ...current,
              draft: confirmedDraft(
                current.draft,
                channelDraft(value),
                request.section,
                object(JSON.parse(request.body)),
              ),
              credentials: Object.fromEntries(
                Object.entries(current.credentials).filter(
                  ([key]) => !request.credentialKeys.includes(key),
                ),
              ),
            }),
            create,
          );
        } else {
          channelForm.confirm(
            (current) => ({
              ...current,
              routing: routingProjection(
                current.routing,
                object(value.definition.routing),
                request.section,
              ),
            }),
            false,
          );
        }
      }
      setNotice(
        value.native_discord_activation
          ? `Changes saved. ${value.native_discord_activation.detail}`
          : 'Changes saved.',
      );
      onDone(hasChannelAddress(value) ? value : undefined);
    } catch (e) {
      if (!canWrite()) return;
      if (e instanceof ServiceError && [401, 403].includes(e.status)) denied(e.status);
      if (
        e instanceof ServiceError &&
        ((e.status === 400 && (!create || e.code !== 'provider_rejected')) ||
          (e.status === 409 &&
            e.code === 'conflict' &&
            e.message.startsWith('channel_creation_pending:') &&
            !request.uncertain))
      ) {
        // This precondition is checked before any update effect. Keep the
        // draft editable; an uncertain write or version conflict keeps its key.
        setPending(undefined);
        if (create && recoverDraft) releaseNewChannelDraft(ownerSubject, request.record);
      } else
        setPending({
          ...request,
          uncertain: true,
          versionConflict: e instanceof ServiceError && e.status === 409 && e.code === 'conflict',
        });
      const message =
        e instanceof Error
          ? e.message
          : 'The result is unknown. Retry the same request to confirm it.';
      channelForm.reportStudioIssues([submissionIssue(message, request)]);
    } finally {
      activeRequest.current = false;
      setBusy(false);
    }
  }
  function submit(kind: 'channel' | 'routing', values: ChannelFormValues) {
    if (!canEdit() || activeRequest.current) return;
    if (pending) {
      void send(pending);
      return;
    }
    if (kind === 'routing' && invalidRouting) return;
    const prepared = prepareChannelSave({
      kind,
      values,
      baseline,
      section,
      discovery: facts.capabilities.gateway,
      capabilities: facts.capabilities,
      entities: channelForm.entities(),
    });
    if (!prepared.valid) {
      channelForm.reportStudioIssues(prepared.issues);
      return;
    }
    submitRequest(prepared.request);
  }
  function submitRequest(request: PendingChannelSave) {
    if (!canEdit() || activeRequest.current || pending) return;
    const values = form.getValues();
    if (create && recoverDraft)
      writeNewChannelDraft(
        ownerSubject,
        values.draft,
        Object.keys(values.credentials).length > 0,
        request.record,
      );
    setPending(request);
    void send(request);
  }
  async function recover() {
    if (!active || !pending || activeRequest.current) return;
    activeRequest.current = true;
    setBusy(true);
    channelForm.reportStudioIssues([]);
    try {
      const current = await recoveryCheck.run(pending.record);
      if (!isMounted()) return;
      setError(
        baseline && current.version > baseline.version
          ? 'The channel has changed. Keep this draft and retry the original request to confirm its result.'
          : 'The original record was found. Retry the same request to confirm completion.',
      );
    } catch (e) {
      if (!isMounted()) return;
      if (e instanceof ServiceError && [401, 403].includes(e.status)) denied(e.status);
      setError(
        e instanceof Error ? e.message : 'Recovery is unavailable. Keep this request for retry.',
      );
    } finally {
      activeRequest.current = false;
      setBusy(false);
    }
  }
  const feedback = (
    <ChannelSaveFeedback
      notice={notice}
      activation={baseline?.native_discord_activation?.detail}
      pending={pending !== undefined}
      busy={busy}
      writable={writable}
      producerPending={pending?.section.kind === 'producer' ? pending : undefined}
      producerVersion={
        section.kind === 'producer' && savedProducer?.index === section.index
          ? savedProducer.version
          : undefined
      }
      onRetry={() => {
        if (pending) void send(pending);
      }}
      onCheck={() => void recover()}
    />
  );
  const locked = !writable || pending !== undefined || busy;
  const errors = pending || busy ? {} : channelForm.errors;
  function saveForm(
    scope: 'channel' | 'routing',
    label: string,
    invalid: boolean,
    controls: ReactNode,
  ) {
    return (
      <Form
        className="service-form"
        data-studio-scope={scope === 'channel' ? 'definition' : 'routing'}
        onInvalidCapture={focusInvalidField}
        onSubmit={(event) => {
          event.preventDefault();
          submit(scope, form.getValues());
        }}
      >
        <fieldset className="channel-form-section" disabled={locked}>
          <ValidationMessageScope value={errors}>{controls}</ValidationMessageScope>
        </fieldset>
        {!pending && (
          <div className="service-actions">
            <Button
              type="submit"
              variant={scope === 'channel' ? 'primary' : 'ghost'}
              disabled={locked || invalid}
            >
              {label}
            </Button>
            {channelForm.isDirty && (
              <Button disabled={locked} onClick={() => channelForm.discardScope(scope, section)}>
                {scope === 'channel' ? 'Discard configuration changes' : 'Discard routing changes'}
              </Button>
            )}
          </div>
        )}
      </Form>
    );
  }
  const fields = (
    <div className="channel-node-editor" ref={editor}>
      {!additional &&
        saveForm(
          'channel',
          section.kind === 'producer'
            ? 'Save producer'
            : section.kind === 'consumer'
              ? 'Save agent settings'
              : 'Save configuration',
          invalidProfile,
          <HmacCredentialsScope
            draft={draft}
            value={credentials}
            create={false}
            saved={baseline?.definition}
          >
            <NodeFields
              value={draft}
              onChange={editDraft}
              credentials={{ value: credentials, onChange: editCredentials }}
              section={section}
              sourceCount={baseline?.definition.sources.length ?? 0}
              retainedAckDelay={object(baseline?.definition.reply).ack_after_ms}
              savedCustomExecution={baseline?.definition.durable_custom_execution}
              facts={facts}
            />
          </HmacCredentialsScope>,
        )}
      {section.kind !== 'producer' &&
        saveForm(
          'routing',
          section.kind === 'channel' ? 'Save routing' : 'Save consumer policy',
          invalidRouting,
          section.kind === 'channel' ? (
            <RoutingFields
              value={routing}
              sources={baseline?.definition.sources}
              onChange={editRouting}
              limitErrors={limitErrors}
            />
          ) : activeConsumer ? (
            <ConsumerPolicyFields
              path={activeConsumerPath}
              value={activeConsumer}
              onChange={(next) =>
                editRouting((current) =>
                  section.id === 'default'
                    ? { ...current, default_consumer: next }
                    : {
                        ...current,
                        consumers: records(current.consumers).map((row) =>
                          row.id === section.id ? next : row,
                        ),
                      },
                )
              }
            />
          ) : (
            <p>This consumer is no longer attached. Select another node.</p>
          ),
        )}
      {(channelForm.issueSummary || error) && (
        <ValidationError
          error={(channelForm.issueSummary ?? error)!}
          canEdit={!pending && !busy}
          root={editor}
        />
      )}
      {feedback}
    </div>
  );
  return (
    <>
      {create ? (
        <Wizard
          channelForm={channelForm}
          active={active}
          owner={ownerSubject}
          facts={facts}
          busy={busy}
          pending={pending !== undefined}
          restored={initialDraft !== undefined}
          privateFields={initialDraft?.privateFields === true}
          onEdit={editDraft}
          onCredentials={editCredentials}
          onCreate={submitRequest}
          onCancel={onCancel}
          header={createHeader}
          defaultModel={defaultModel}
          feedback={
            error ? (
              <>
                <p role="alert">{error}</p>
                {feedback}
              </>
            ) : (
              feedback
            )
          }
        />
      ) : renderEditor ? (
        renderEditor(fields)
      ) : (
        fields
      )}
      {navigation.prompt}
    </>
  );
}
