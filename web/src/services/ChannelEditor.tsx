import { channelResponseMatches } from './channelEvidence';
import { useDefaultModel } from './channelForm/defaultModel';
import { useChannelWriteGuard } from './useChannelWriteGuard';
import { HmacCredentialsScope } from './channelForm/HmacCredentialsScope';
import { ValidationMessageScope } from './channelForm/ValidationPath';
import { useChannelDraftGuard } from './channelForm/useChannelDraftGuard';
import {
  clearNewChannelDraft,
  releaseNewChannelDraft,
  writeNewChannelDraft,
  type NewChannelDraft,
} from './channelForm/newChannelDraft';
import { providerSlugMessage } from './studio/contracts/fields';
import { hasInvalidProfile } from './studio/contracts/profile';
import { revealInvalidField } from './channelForm/AdvancedFields';
import { ChannelSaveFeedback, type PendingChannelSave } from './channelForm/ChannelSaveFeedback';
import { ValidationError } from './channelForm/ValidationError';
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';
import { Button } from '../ui/Button';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Form } from '../ui/Form';
import { focusElement } from '../ui/focus/focusElement';
import { useChannelForm, type ChannelFormValues } from './channelForm/formState';
import { studioIssue } from './studio/fieldRegistry';
import { prepareChannelSave } from './studio/compile';
import { useChannelSave, useChannelRecoveryCheck } from '../data/services/channels/save';
import { ServiceError, type Denied } from './client';
import { useRelayCapabilities } from './RelayCapabilities';
import { NodeFields } from './channelForm/NodeFields';
import { ConsumerPolicyFields, RoutingFields } from './channelForm/RoutingFields';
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
import { customExecutionWaiting } from './channelForm/customExecution';
export type { EditorSection } from './channelForm/model';
import { hasChannelAddress, type Channel } from './channelTypes';
export { hasChannelAddress, type Channel, type ChannelListItem } from './channelTypes';
export { DeleteChannel } from './DeleteChannel';

function focusInvalidField(event: FormEvent<HTMLFormElement>) {
  const first = event.currentTarget.querySelector<HTMLElement>('input:invalid, textarea:invalid');
  revealInvalidField(first ?? (event.target as HTMLElement));
  focusElement(first);
}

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
  readonly onDone: (channel?: Channel) => void;
  readonly denied: Denied;
}) {
  const editor = useRef<HTMLDivElement>(null);
  const discovery = useRelayCapabilities();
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
  const edited = channelForm.isDirty;
  const create = !baseline;
  const hmacValidation = { draft, value: credentials, create, saved: baseline?.definition };
  const canWrite = useChannelWriteGuard(create || writable);
  const canEdit = useChannelWriteGuard(active && (create || writable));
  const isMounted = useChannelWriteGuard(true);
  const profile = object(draft.profile);
  const model = object(profile.model);
  const provider = object(draft.provider);
  const target = object(provider.target).type;
  const defaultModel = useDefaultModel(
    active &&
      create &&
      !initialDraft &&
      !pending &&
      provider.slug === 'cma_codex' &&
      (target === undefined || target === 'profile') &&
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
      if (edited) channelForm.edit('draft', next);
      else form.reset({ ...current, draft: next });
      if (recoverDraft && edited)
        writeNewChannelDraft(
          ownerSubject,
          next,
          initialDraft?.privateFields === true || Object.keys(credentials).length > 0,
        );
    },
  );
  const navigation = useChannelDraftGuard(
    (active || !create) && (edited || pending !== undefined),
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
  const checkingCustomSupport = create && customExecutionWaiting(discovery, draft);
  const additional = section.kind === 'consumer' && section.id !== 'default';
  const { consumer: activeConsumer, path: activeConsumerPath } = selectedConsumer(routing, section);
  const editingProfile = create || (section.kind === 'consumer' && section.id === 'default');
  const providerError = create && providerSlugMessage(provider.slug);
  const invalidProfile = !!providerError || (editingProfile && hasInvalidProfile(profile, create));
  const limitErrors = routingLimitErrors(routing);
  const invalidRouting =
    (section.kind === 'channel' &&
      (Object.values(limitErrors).some(Boolean) || hasInvalidRouting(routing))) ||
    (section.kind === 'consumer' &&
      (!activeConsumer || Boolean(consumerNameError(activeConsumer.name))));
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
      channelForm.reportStudioIssues([studioIssue(message, request.entities)]);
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
      discovery,
      entities: channelForm.entities(),
    });
    if (!prepared.valid) {
      channelForm.reportStudioIssues(prepared.issues);
      return;
    }
    const { request } = prepared;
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
  const fields = (
    <div className="channel-node-editor" ref={editor}>
      {create && initialDraft?.privateFields ? (
        <AsyncStatus as="p" live="polite">
          Draft restored. Re-enter any private credentials, environment overrides or MCP server
          settings before creating.
        </AsyncStatus>
      ) : null}
      {!additional ? (
        <Form
          className="service-form"
          onInvalidCapture={focusInvalidField}
          onSubmit={(event) => {
            event.preventDefault();
            submit('channel', form.getValues());
          }}
        >
          <fieldset
            className="channel-form-section"
            disabled={!writable || pending !== undefined || busy}
          >
            <ValidationMessageScope value={!pending && !busy ? channelForm.errors : {}}>
              <HmacCredentialsScope {...hmacValidation}>
                <NodeFields
                  active={active}
                  draft={draft}
                  onChange={editDraft}
                  credentials={credentials}
                  onCredentials={editCredentials}
                  section={section}
                  create={create}
                  sourceCount={baseline?.definition.sources.length ?? 0}
                  retainedAckDelay={object(baseline?.definition.reply).ack_after_ms}
                  savedCustomExecution={baseline?.definition.durable_custom_execution}
                  denied={denied}
                />
              </HmacCredentialsScope>
            </ValidationMessageScope>
          </fieldset>
          {defaultModel.status === 'loading' ? (
            <AsyncStatus as="p" live="polite">
              Loading deployment default…
            </AsyncStatus>
          ) : null}
          {defaultModel.status === 'missing' || defaultModel.status === 'unavailable' ? (
            <div>
              <AsyncStatus as="p" live="polite">
                {defaultModel.status === 'missing'
                  ? 'No deployment default model is configured. Enter a model.'
                  : 'The deployment default model is unavailable. Enter a model or retry.'}
              </AsyncStatus>
              <Button type="button" onClick={defaultModel.retry}>
                Retry default model
              </Button>
            </div>
          ) : null}
          {!pending ? (
            <Button
              type="submit"
              variant="primary"
              disabled={!writable || busy || checkingCustomSupport || invalidProfile}
            >
              {checkingCustomSupport
                ? discovery.status === 'loading'
                  ? 'Checking support…'
                  : 'Check support to continue'
                : create
                  ? 'Create channel'
                  : section.kind === 'producer'
                    ? 'Save producer'
                    : section.kind === 'consumer'
                      ? 'Save agent settings'
                      : 'Save channel'}
            </Button>
          ) : null}
        </Form>
      ) : null}
      {!create && (section.kind === 'channel' || section.kind === 'consumer') ? (
        <Form
          className="service-form"
          onInvalidCapture={focusInvalidField}
          onSubmit={(event) => {
            event.preventDefault();
            submit('routing', form.getValues());
          }}
        >
          <fieldset
            className="channel-form-section"
            disabled={!writable || pending !== undefined || busy}
          >
            <ValidationMessageScope value={!pending && !busy ? channelForm.errors : {}}>
              {section.kind === 'channel' ? (
                <RoutingFields
                  value={routing}
                  sources={baseline?.definition.sources}
                  onChange={editRouting}
                  limitErrors={limitErrors}
                />
              ) : activeConsumer ? (
                <>
                  {additional ? (
                    <p className="channel-field-hint">
                      Provider: {String(object(activeConsumer.provider).slug ?? 'unavailable')}.
                      Agent destination and credentials remain attached to this consumer.
                    </p>
                  ) : null}
                  <ConsumerPolicyFields
                    path={activeConsumerPath}
                    value={activeConsumer}
                    onChange={(next) =>
                      editRouting((current) =>
                        section.id === 'default'
                          ? { ...current, default_consumer: next }
                          : {
                              ...current,
                              consumers: records(current.consumers).map((v) =>
                                v.id === section.id ? next : v,
                              ),
                            },
                      )
                    }
                  />
                </>
              ) : (
                <p>This consumer is no longer attached. Select another node.</p>
              )}
            </ValidationMessageScope>
          </fieldset>
          {!pending ? (
            <Button type="submit" disabled={!writable || busy || invalidRouting}>
              {section.kind === 'channel' ? 'Save routing' : 'Save consumer policy'}
            </Button>
          ) : null}
        </Form>
      ) : null}
      {channelForm.issueSummary || error ? (
        <ValidationError
          error={channelForm.issueSummary ?? error!}
          canEdit={!pending && !busy}
          root={editor}
        />
      ) : null}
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
    </div>
  );
  return (
    <>
      {renderEditor ? renderEditor(fields) : fields}
      {navigation.prompt}
    </>
  );
}
