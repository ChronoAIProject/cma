import { channelResponseMatches } from '../channelEvidence';
import { useChannelDefaultModel } from '../channelForm/defaultModel';
import { useChannelWriteGuard } from '../useChannelWriteGuard';
import { useChannelDraftGuard } from '../channelForm/useChannelDraftGuard';
import {
  clearNewChannelDraft,
  releaseNewChannelDraft,
  writeNewChannelDraft,
  type NewChannelDraft,
} from '../channelForm/newChannelDraft';
import { type PendingChannelSave } from '../channelForm/ChannelSaveFeedback';
import { useEffect, useRef, useState } from 'react';
import { useStudioForm } from './session';
import type { ChannelFormValues } from './types';
import { submissionIssue } from './fieldRegistry';
import { prepareChannelSave, previewChannelSave } from './compile';
import { previewDraft } from './configurationPreview';
import { useChannelSave, useChannelRecoveryCheck } from '../../data/services/channels/save';
import { ServiceError, type Denied } from '../client';
import { useConnectionFacts } from './ConnectionPanel';
import {
  consumerNameError,
  hasInvalidRouting,
  routingLimitErrors,
  selectedConsumer,
} from './contracts/routing';
import {
  channelDraft,
  confirmedDraft,
  object,
  routingProjection,
  type EditorSection,
  type Fields,
} from '../channelForm/model';
import { hasChannelAddress, type Channel } from '../channelTypes';

export function useStudioSession({
  channel,
  active = true,
  resumeDraftOnOpen = true,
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
  readonly resumeDraftOnOpen?: boolean;
  readonly writable?: boolean;
  readonly section?: EditorSection;
  readonly ownerSubject?: string;
  readonly recoverDraft?: boolean;
  readonly initialDraft?: NewChannelDraft;
  readonly onPendingChange?: (pending: boolean) => void;
  readonly onDone: (channel?: Channel) => void;
  readonly denied: Denied;
}) {
  const [baseline, setBaseline] = useState(channel);
  const channelForm = useStudioForm(channel, ownerSubject, initialDraft);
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
  const defaultModel = useChannelDefaultModel(
    active && create && !initialDraft && !pending,
    ownerSubject,
    channelForm,
    () => !activeRequest.current,
    (next) => {
      if (recoverDraft)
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
  const { consumer: activeConsumer, path: activeConsumerPath } = selectedConsumer(routing, section);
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
  const compileInput = (kind: 'channel' | 'routing', values: ChannelFormValues) => ({
    kind,
    values,
    baseline,
    section,
    discovery: facts.capabilities.gateway,
    capabilities: facts.capabilities,
    entities: channelForm.entities(),
  });
  function submit(kind: 'channel' | 'routing', values: ChannelFormValues) {
    if (!canEdit() || activeRequest.current) return;
    if (pending) {
      void send(pending);
      return;
    }
    if (kind === 'routing' && invalidRouting) return;
    const prepared = prepareChannelSave(compileInput(kind, values));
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
  return {
    baseline,
    channelForm,
    facts,
    create,
    pending,
    busy,
    error,
    notice,
    savedProducer,
    defaultModel,
    limitErrors,
    invalidRouting,
    activeConsumer,
    activeConsumerPath,
    editDraft,
    editCredentials,
    editRouting,
    navigation,
    submitRequest,
    submit: (scope: 'channel' | 'routing') => submit(scope, form.getValues()),
    preview: () =>
      previewDraft(section, form.getValues(), form.formState.defaultValues, (kind, values) =>
        previewChannelSave(compileInput(kind, values)),
      ),
    retry: () => {
      if (pending) void send(pending);
    },
    check: () => void recover(),
  };
}
