import { channelResponseMatches } from './channelEvidence';
import { useDefaultModel } from './channelForm/defaultModel';
import { useChannelWriteGuard } from './useChannelWriteGuard';
import { HmacCredentialsScope } from './channelForm/HmacCredentialsScope';
import { ValidationMessageScope } from './channelForm/ValidationPath';
import { useDraftReloadWarning } from './channelForm/useDraftReloadWarning';
import {
  clearNewChannelDraft,
  releaseNewChannelDraft,
  writeNewChannelDraft,
  type NewChannelDraft,
} from './channelForm/newChannelDraft';
import { providerSlugMessage, validateConnectorFields } from './channelForm/connectorValidation';
import { hasInvalidProfile, validateProfile } from './channelForm/profileIdentifiers';
import { channelNameRequired } from './channelForm/ChannelPolicyFields';
import { validateReplyFields } from './channelForm/replyValidation';
import { revealInvalidField } from './channelForm/AdvancedFields';
import { ValidationError } from './channelForm/ValidationError';
import { useEffect, useRef, useState } from 'react';
import { Button } from '../ui/Button';
import { segment, ServiceError, serviceRequest, type Denied } from './client';
import { useRelayCapabilities } from './RelayCapabilities';
import { validateRelayAuthoring } from './channelForm/relayAuthoring';
import { validateAuthoringRules } from './channelForm/authoringRules';
import { NodeFields, nodeCredentials } from './channelForm/NodeFields';
import {
  consumerNameError,
  ConsumerPolicyFields,
  initialRouting,
  RoutingFields,
  routingLimitErrors,
  routingRequest,
  selectedConsumer,
} from './channelForm/RoutingFields';
import { hasInvalidRouting } from './channelForm/routingValidation';
import {
  channelDraft,
  channelCredentials,
  channelRequest,
  confirmedDraft,
  newChannelDraft,
  object,
  records,
  selectedDraft,
  text,
  validChannelModel,
  type EditorSection,
  type Fields,
} from './channelForm/model';
import { customExecutionRequest, customExecutionWaiting } from './channelForm/customExecution';
export type { EditorSection } from './channelForm/model';
import { hasChannelAddress, type Channel, type ChannelListItem } from './channelTypes';
export { hasChannelAddress, type Channel, type ChannelListItem } from './channelTypes';
interface Pending {
  uncertain?: boolean;
  key: string;
  body: string;
  record: string;
  path: string;
  method: 'POST' | 'PUT';
  section: EditorSection;
  kind: 'channel' | 'routing';
  credentialKeys: readonly string[];
}
export function ChannelEditor({
  channel,
  active = true,
  writable = true,
  section = { kind: 'channel' },
  ownerSubject = '',
  recoverDraft = false,
  initialDraft,
  onPendingChange,
  onDone,
  denied,
}: {
  readonly channel?: Channel;
  readonly active?: boolean;
  readonly writable?: boolean;
  readonly section?: EditorSection;
  readonly ownerSubject?: string;
  readonly recoverDraft?: boolean;
  readonly initialDraft?: NewChannelDraft;
  readonly onPendingChange?: (pending: boolean) => void;
  readonly onDone: (channel?: Channel) => void;
  readonly denied: Denied;
}) {
  const editor = useRef<HTMLDivElement>(null);
  const discovery = useRelayCapabilities();
  const [baseline, setBaseline] = useState(channel);
  const [draft, setDraft] = useState(
    () => initialDraft?.fields ?? (channel ? channelDraft(channel) : newChannelDraft(ownerSubject)),
  );
  const [routing, setRouting] = useState(() =>
    channel?.definition.routing ? object(channel.definition.routing) : initialRouting(),
  );
  const [credentials, setCredentials] = useState<Fields>({});
  const [pending, setPending] = useState<Pending>();
  const [error, setError] = useState<string>();
  const [notice, setNotice] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [edited, setEdited] = useState(false);
  const create = !baseline;
  const hmacValidation = { draft, value: credentials, create, saved: baseline?.definition };
  const canWrite = useChannelWriteGuard(create || writable);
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
      if (model.model !== undefined) return;
      const next = { ...draft, profile: { ...profile, model: { ...model, model: value } } };
      setDraft(next);
      if (recoverDraft && edited)
        writeNewChannelDraft(
          ownerSubject,
          next,
          initialDraft?.privateFields === true || Object.keys(credentials).length > 0,
        );
    },
  );
  useDraftReloadWarning(active && ((create && edited) || pending !== undefined));
  useEffect(() => {
    onPendingChange?.(pending !== undefined);
  }, [onPendingChange, pending]);
  function editDraft(next: Fields) {
    if (!canWrite() || pending || busy) return;
    setEdited(true);
    setError(undefined);
    setDraft(next);
    if (create && recoverDraft)
      writeNewChannelDraft(
        ownerSubject,
        next,
        initialDraft?.privateFields === true || Object.keys(credentials).length > 0,
      );
  }
  function editCredentials(next: Fields) {
    if (!canWrite() || pending || busy) return;
    setEdited(true);
    setError(undefined);
    setCredentials(next);
    if (create && recoverDraft) writeNewChannelDraft(ownerSubject, draft, true);
  }
  function editRouting(next: Fields | ((current: Fields) => Fields)) {
    if (!canWrite() || pending || busy) return;
    setError(undefined);
    setRouting(next);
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
  async function send(request: Pending) {
    if (!canWrite() || busy) return;
    setBusy(true);
    setError(undefined);
    setNotice(undefined);
    try {
      const value = await serviceRequest<ChannelListItem>('event-gateway', request.path, {
        method: request.method,
        body: request.body,
        headers: { 'Idempotency-Key': request.key },
      });
      if (baseline && (!hasChannelAddress(value) || !channelResponseMatches(baseline, value)))
        throw new Error(
          'The saved channel identity or version could not be confirmed. Keep the original request and refresh.',
        );
      setPending(undefined);
      setEdited(false);
      if (create && recoverDraft) clearNewChannelDraft(ownerSubject, request.record);
      if (hasChannelAddress(value)) {
        setBaseline(value);
        if (request.kind === 'channel') {
          setDraft((current) =>
            confirmedDraft(
              current,
              channelDraft(value),
              request.section,
              object(JSON.parse(request.body)),
            ),
          );
          setCredentials((current) =>
            Object.fromEntries(
              Object.entries(current).filter(([key]) => !request.credentialKeys.includes(key)),
            ),
          );
        } else {
          const confirmed = object(value.definition.routing);
          setRouting((current) => routingProjection(current, confirmed, request.section));
        }
      }
      setNotice(
        value.native_discord_activation
          ? `Changes saved. ${value.native_discord_activation.detail}`
          : 'Changes saved.',
      );
      onDone(hasChannelAddress(value) ? value : undefined);
    } catch (e) {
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
      } else setPending({ ...request, uncertain: true });
      setError(
        e instanceof Error
          ? e.message
          : 'The result is unknown. Retry the same request to confirm it.',
      );
    } finally {
      setBusy(false);
    }
  }
  function submit(kind: 'channel' | 'routing') {
    if (!canWrite() || busy) return;
    if (pending) {
      void send(pending);
      return;
    }
    if (kind === 'routing' && invalidRouting) return;
    try {
      const record = baseline?.record_id ?? crypto.randomUUID();
      let projected = baseline ? selectedDraft(channelDraft(baseline), draft, section) : draft;
      if (kind === 'channel' && (create || section.kind === 'channel')) {
        const name = text(projected.name).trim();
        if (!name) throw new Error(`/name: ${channelNameRequired}`);
        projected = { ...projected, name };
      }
      if (create && kind === 'channel' && !validChannelModel(model.model))
        throw new Error('/profile/model/model: Enter a model (up to 512 bytes).');
      const selectedCredentials = baseline
        ? nodeCredentials(credentials, section, projected)
        : channelCredentials(credentials, projected, true);
      if (kind === 'channel') {
        if (providerError) throw new Error(`/provider/slug: ${providerError}`);
        if (editingProfile) validateProfile(projected, create);
        validateConnectorFields(projected);
        validateReplyFields(projected, baseline ? channelDraft(baseline) : undefined);
        validateRelayAuthoring(
          discovery,
          projected,
          baseline ? channelDraft(baseline) : undefined,
          selectedCredentials,
        );
        validateAuthoringRules(discovery, projected, baseline ? channelDraft(baseline) : undefined);
      }
      const body: Fields =
        kind === 'routing'
          ? {
              expected_version: baseline?.version,
              routing: routingRequest(
                routingProjection(
                  baseline?.definition.routing
                    ? object(baseline.definition.routing)
                    : initialRouting(),
                  routing,
                  section,
                ),
              ),
            }
          : {
              ...channelRequest(projected, selectedCredentials, baseline, record),
              ...(!baseline ? customExecutionRequest(discovery, projected) : {}),
            };
      const request: Pending = {
        key: crypto.randomUUID(),
        body: JSON.stringify(body),
        record,
        path: baseline
          ? `/v1/channels/${segment(baseline.channel_id)}${kind === 'routing' ? '/routing' : ''}`
          : '/v1/channels',
        method: baseline ? 'PUT' : 'POST',
        section,
        kind,
        credentialKeys: Object.keys(object(body.credentials)).flatMap((key) =>
          key === 'hmac_secrets' ? ['hmac_secrets', 'replace_hmac'] : [key],
        ),
      };
      if (create && recoverDraft)
        writeNewChannelDraft(ownerSubject, draft, Object.keys(credentials).length > 0, record);
      setPending(request);
      void send(request);
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Review the channel fields.');
    }
  }
  async function recover() {
    if (!pending) return;
    setBusy(true);
    try {
      const current = await serviceRequest<Channel>(
        'event-gateway',
        `/v1/channel-records/${segment(pending.record)}`,
      );
      setError(
        baseline && current.version > baseline.version
          ? 'The channel has changed. Keep this draft and retry the original request to confirm its result.'
          : 'The original record was found. Retry the same request to confirm completion.',
      );
    } catch (e) {
      if (e instanceof ServiceError && [401, 403].includes(e.status)) denied(e.status);
      setError(
        e instanceof Error ? e.message : 'Recovery is unavailable. Keep this request for retry.',
      );
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="channel-node-editor" ref={editor}>
      {create && initialDraft?.privateFields ? (
        <p role="status">
          Draft restored. Re-enter any private credentials, environment overrides or MCP server
          settings before creating.
        </p>
      ) : null}
      {!additional ? (
        <form
          className="service-form"
          onInvalidCapture={(event) => {
            const first = event.currentTarget.querySelector<HTMLElement>(
              'input:invalid, textarea:invalid',
            );
            revealInvalidField(first ?? (event.target as HTMLElement));
            first?.focus();
          }}
          onSubmit={(e) => {
            e.preventDefault();
            submit('channel');
          }}
        >
          <fieldset
            className="channel-form-section"
            disabled={!writable || pending !== undefined || busy}
          >
            <ValidationMessageScope value={!pending && !busy ? error : undefined}>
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
            <p role="status">Loading deployment default…</p>
          ) : null}
          {defaultModel.status === 'missing' || defaultModel.status === 'unavailable' ? (
            <div>
              <p role="status">
                {defaultModel.status === 'missing'
                  ? 'No deployment default model is configured. Enter a model.'
                  : 'The deployment default model is unavailable. Enter a model or retry.'}
              </p>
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
        </form>
      ) : null}
      {!create && (section.kind === 'channel' || section.kind === 'consumer') ? (
        <form
          className="service-form"
          onSubmit={(e) => {
            e.preventDefault();
            submit('routing');
          }}
        >
          <fieldset
            className="channel-form-section"
            disabled={!writable || pending !== undefined || busy}
          >
            <ValidationMessageScope value={!pending && !busy ? error : undefined}>
              {section.kind === 'channel' ? (
                <RoutingFields value={routing} onChange={editRouting} limitErrors={limitErrors} />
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
        </form>
      ) : null}
      {error ? <ValidationError error={error} canEdit={!pending && !busy} root={editor} /> : null}
      {notice ? (
        <p role="status">{notice}</p>
      ) : baseline?.native_discord_activation ? (
        <p role="status">{baseline.native_discord_activation.detail}</p>
      ) : null}
      {pending ? (
        <div className="service-actions">
          <Button variant="primary" disabled={!writable || busy} onClick={() => void send(pending)}>
            {busy ? 'Submitting…' : 'Retry same request'}
          </Button>
          <Button disabled={busy} onClick={() => void recover()}>
            Check original channel
          </Button>
        </div>
      ) : null}
    </div>
  );
}
function routingProjection(base: Fields, draft: Fields, section: EditorSection): Fields {
  if (section.kind === 'channel')
    return { ...draft, default_consumer: base.default_consumer, consumers: base.consumers };
  if (section.kind !== 'consumer') return base;
  if (section.id === 'default') return { ...base, default_consumer: draft.default_consumer };
  const next = records(draft.consumers).find((v) => v.id === section.id);
  return {
    ...base,
    consumers: records(base.consumers).map((v) => (v.id === section.id && next ? next : v)),
  };
}
export { DeleteChannel } from './DeleteChannel';
