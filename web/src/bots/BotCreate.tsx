import { useCommand } from '../data/command';
import { AsyncStatus } from '../ui/AsyncStatus';
import { focusElement } from '../ui/focus/focusElement';
import { useContext, useEffect, useRef, useState } from 'react';
import { useForm, useWatch, type UseFormSetValue } from 'react-hook-form';
import { PageHeader } from '../ui/PageHeader';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import type { CreateBot } from '@cma/client';
import { routePath, type AppRoute } from '../routing/routes';
import type { CreationClient, CreationProfile } from '../create/client';
import '../create/Create.css';
import styles from './BotCreate.module.css';
import sizing from '../ui/AutosizeTextarea.module.css';
import { Button } from '../ui/Button';
import { IconRefreshOutline16 } from '../ui/icons';
import { Form } from '../ui/Form';
import { Input } from '../ui/Input';
import { Picker } from '../ui/Picker';
import { FormField } from '../ui/forms/FormField';
import { fieldState } from '../ui/forms/fieldBinding';
import { triggerFormStep } from '../ui/forms/structuredResolver';
import { useUnsavedFormNavigation } from '../ui/forms/useUnsavedFormNavigation';
import { definiteRefusal, problem, readProblem, type BotClient } from './model';
import { BotPolicy } from './BotPolicy';
import {
  consumerConnectionStep,
  consumerPolicyStep,
  effortChoices,
  validateConsumerConnection,
  validateConsumerPolicy,
  type BotCreationDraft,
} from './BotCreateForm';
import { QueryIdentity } from '../data/queryIdentity';
import { botConnections } from '../data/bots/reads';
import { useRead } from '../data/read/useRead';
import { useProfileViewsClient } from '../api/context';
import { ServicePicker } from '../profiles/pickers/ServicePicker';
import { SkillPicker } from '../profiles/pickers/SkillPicker';
import { ConnectionWizard } from '../connections/ConnectionWizard';
import { connectionTargetFrom } from './connectionTarget';
import type { ConnectionTarget } from '../connections/client';

const SYSTEM_IMAGE_NAME = 'System default image';
const unconfirmedCreationPrompt = {
  title: 'Leave with creation unconfirmed?',
  description: 'The request is saved in this browser tab. Return to New consumer to recover it.',
  leaveLabel: 'Leave',
};

export interface CreationIntent {
  readonly body: CreateBot;
  readonly key: string;
  readonly profileName: string;
  readonly botName: string;
  readonly sandboxProfileName?: string;
  readonly workspaceProfileName?: string;
}
export function BotCreate({
  client,
  profiles: _profiles,
  onNavigate,
  intent,
  retain,
  initialName = '',
  initialProfile: _initialProfile,
}: {
  readonly client: BotClient;
  readonly profiles: CreationClient;
  readonly onNavigate: (route: AppRoute) => void;
  readonly intent?: CreationIntent;
  readonly retain: (value: CreationIntent | undefined) => boolean | void;
  readonly initialName?: string;
  readonly initialProfile?: CreationProfile;
}) {
  // Keep the creation client in the boundary for historical setup links.
  void _profiles;
  const [step, setStep] = useState(intent === undefined ? 0 : 3);
  const catalog = useProfileViewsClient()?.authoring;
  const initialAgent =
    _initialProfile?.kind === 'agent' ? _initialProfile.revision.content : undefined;
  const form = useForm<BotCreationDraft>({
    defaultValues: {
      name: initialName,
      botId: '',
      repository: '',
      model: initialAgent?.model ?? '',
      effort: initialAgent?.thinkingEffort ?? 'medium',
      permission: initialAgent?.permissionLevel ?? 'guarded',
      systemPrompt: initialAgent?.systemPrompt ?? '',
      scopes: [],
      skills: [],
      admission: '',
      senders: '',
      autoFinal: true,
      ackSeconds: '2',
    },
  });
  const {
    control,
    formState: { isDirty },
  } = form;
  const setValue: UseFormSetValue<BotCreationDraft> = (path, value) =>
    form.setValue(path, value, { shouldDirty: true });
  const navigation = useUnsavedFormNavigation(
    isDirty || intent !== undefined,
    intent === undefined ? undefined : unconfirmedCreationPrompt,
  );
  const draft = useWatch({ control, compute: (values) => values });
  const { name, botId, repository, model, effort, permission, systemPrompt, scopes, skills } =
    draft;
  const [failure, setFailure] = useState<string>();
  const [connectionTarget, setConnectionTarget] = useState<ConnectionTarget>();
  const submitting = useRef(false);
  const heading = useRef<HTMLHeadingElement>(null);
  const authority = useContext(QueryIdentity);
  const connections = useRead(botConnections, null);
  const connectionProblem = readProblem(connections);
  const choices = connections.state === 'ready' ? connections.value : undefined;
  const choosable = connections.state === 'ready' && connections.fresh;
  // Polling is silent. Only a refresh by the user is announced, until something casts doubt on it.
  const refreshing = connections.refreshRequested;
  const [refreshed, setRefreshed] = useState(false);
  if (refreshed && !choosable) setRefreshed(false);
  const unconfirmed = choices !== undefined && !choosable && !refreshing;
  const connectionFor = (id: string) =>
    choosable ? choices?.find((connection) => connection.connection_ref === id) : undefined;
  const selected = connectionFor(botId);
  const historicalRevision =
    intent?.body.event_worker_profile?.revision ?? intent?.body.profile?.revision;
  const connection = validateConsumerConnection(draft, selected !== undefined);
  const policy = validateConsumerPolicy(draft);
  const ready = [connection.valid, true, policy.valid];
  const creation = useCommand({
    send: (body: CreateBot, { idempotencyKey, signal }) =>
      client.bots.create(body, { idempotencyKey, signal }),
  });
  const busy = creation.isPending;
  useEffect(() => {
    focusElement(heading.current);
  }, [step]);
  const submit = async () => {
    if (!authority.canRead() || submitting.current || busy) return;
    const values = form.getValues();
    const selected = connectionFor(values.botId);
    const connectionStep = consumerConnectionStep(selected !== undefined);
    if (step < 3) {
      if (step === 0 && !triggerFormStep(form, connectionStep)) return;
      if (step === 2 && !triggerFormStep(form, consumerPolicyStep)) return;
      setStep(step + 1);
      return;
    }
    const policy = validateConsumerPolicy(values);
    const reply = policy.valid ? policy.value : undefined;
    if (intent === undefined && (!connectionStep.validate(values).valid || !reply?.admission))
      return;
    const command =
      intent ??
      (!reply?.admission || selected === undefined
        ? undefined
        : {
            key: crypto.randomUUID(),
            profileName: SYSTEM_IMAGE_NAME,
            botName: selected.label,
            body: {
              name: values.name,
              connection_ref: selected.connection_ref,
              ...(values.repository.trim() === ''
                ? {}
                : { repository: { url: values.repository.trim() } }),
              agent: {
                model: values.model.trim() || undefined,
                reasoning_effort: values.effort,
                permission_mode: values.permission,
                system_prompt: values.systemPrompt,
                skills: values.skills.map(({ id, version }) => ({ id, version })),
                permissions: { services: values.scopes },
              },
              admission: reply.admission,
              reply: { auto_final: values.autoFinal, ack_after_ms: reply.ack },
            } as CreateBot,
          });
    if (command === undefined) return;
    if (retain(command) === false) return;
    submitting.current = true;
    setFailure(undefined);
    try {
      const bot = await creation.run(command.body, command.key);
      if (!authority.canRead()) return;
      if (retain(undefined) === false) return;
      navigation.release();
      onNavigate({ kind: 'bot', botId: bot.bot_id });
    } catch (error) {
      if (!authority.canRead() || (error instanceof DOMException && error.name === 'AbortError'))
        return;
      setFailure(problem(error));
      setConnectionTarget(connectionTargetFrom(error));
      if (definiteRefusal(error)) retain(undefined);
    } finally {
      submitting.current = false;
    }
  };
  useDocumentTitle('New consumer');
  const labels = [
    'Choose an Event Gateway connection',
    'Configure the Agent inline',
    'Choose message rules',
    'Review and create',
  ];
  return (
    <section aria-labelledby="bot-create-title">
      <div className="bots__header">
        <PageHeader
          breadcrumb={[
            { label: 'Event Gateway' },
            {
              label: 'Consumers',
              href: routePath({ kind: 'bots' }),
              onSelect: () => onNavigate({ kind: 'bots' }),
            },
            { label: 'New consumer' },
          ]}
          title="New consumer"
          headingId="bot-create-title"
        />
      </div>
      <div className="bots__body">
        {navigation.navigationPrompt}
        <Form
          className="bots__form"
          noValidate
          onSubmit={(event) => {
            event.preventDefault();
            void submit();
          }}
        >
          <ol className="bots__steps" aria-label="Consumer creation steps">
            {labels.map((label, index) => (
              <li key={label} aria-current={step === index ? 'step' : undefined}>
                {label}
              </li>
            ))}
          </ol>
          <h2 ref={heading} tabIndex={-1}>
            {labels[step]}
          </h2>
          {step !== 0 ? null : (
            <>
              <FormField
                className="bots__field"
                label="Consumer name"
                hint="Use a short name on one line."
                revision={name}
                state={fieldState(
                  name,
                  name
                    ? connection.issues.find((issue) => issue.path[0] === 'name')?.message
                    : undefined,
                )}
              >
                {(binding) => (
                  <Input
                    {...binding}
                    value={name}
                    onChange={(event) => setValue('name', event.target.value)}
                  />
                )}
              </FormField>
              <div className="bots__field">
                <span>Event Gateway connection</span>
                <Picker
                  label="Event Gateway connection"
                  value={botId}
                  options={[
                    {
                      value: '',
                      label:
                        choices === undefined
                          ? 'Loading Event Gateway connections'
                          : 'Choose an Event Gateway connection',
                    },
                    ...(choices ?? []).map((connection) => ({
                      value: connection.connection_ref,
                      label: connection.label,
                    })),
                  ]}
                  onChange={(value) => setValue('botId', value)}
                  disabled={!choosable}
                />
              </div>
              <p className="bots__hint">
                Complete a channel connection in Event Gateway, then refresh this list.
              </p>
              <div className="bots__actions">
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => onNavigate({ kind: 'event_gateway' })}
                >
                  Open Event Gateway
                </Button>
                <Button
                  variant="outline"
                  size="sm"
                  icon={<IconRefreshOutline16 />}
                  aria-label="Refresh Event Gateway connections"
                  aria-disabled={refreshing || undefined}
                  onClick={() => {
                    if (!refreshing) void connections.refresh().then(setRefreshed);
                  }}
                >
                  Refresh
                </Button>
                <AsyncStatus as="span" live="polite" className="bots__refresh-status">
                  {refreshing
                    ? 'Refreshing Event Gateway connections…'
                    : unconfirmed && connectionProblem === undefined
                      ? 'The connections must be checked again before you can choose one.'
                      : refreshed
                        ? 'Event Gateway connections refreshed.'
                        : null}
                </AsyncStatus>
              </div>
              {connectionProblem === undefined || refreshing ? null : (
                <AsyncStatus as="p" live="assertive">
                  {connectionProblem}
                </AsyncStatus>
              )}
              {choices?.length === 0 ? (
                <p>No ready connections. Complete channel setup in Event Gateway first.</p>
              ) : null}
            </>
          )}
          {step !== 1 ? null : (
            <div className="agent-lifecycle-step">
              <label className="bots__field">
                GitHub repository workspace (optional)
                <Input
                  type="url"
                  placeholder="https://github.com/org/repository"
                  value={repository}
                  onChange={(event) => setValue('repository', event.target.value)}
                />
              </label>
              <div className="agent-lifecycle-grid">
                <label>
                  Model
                  <Input
                    value={model}
                    onChange={(event) => setValue('model', event.target.value)}
                    placeholder="System default"
                  />
                </label>
                <label>
                  Reasoning effort
                  <Picker
                    value={effort}
                    onChange={(choice) => setValue('effort', choice)}
                    label="Reasoning effort"
                    options={effortChoices.map((choice) => ({ value: choice, label: choice }))}
                  />
                </label>
                <label>
                  Permission level
                  <Picker
                    value={permission}
                    onChange={(choice) => setValue('permission', choice)}
                    label="Permission level"
                    options={[
                      { value: 'guarded', label: 'Guarded' },
                      { value: 'autonomous', label: 'Autonomous' },
                    ]}
                  />
                </label>
              </div>
              <label className="bots__field">
                System prompt
                <span className={`${sizing.insetPanel} ${styles.systemPrompt}`}>
                  <textarea
                    className={`profile-textarea ${sizing.endInset}`}
                    rows={4}
                    value={systemPrompt}
                    onChange={(event) => setValue('systemPrompt', event.target.value)}
                    maxLength={32768}
                  />
                </span>
              </label>
              <fieldset className="agent-lifecycle-checks">
                <legend>Agent key scope</legend>
                <ServicePicker
                  catalog={catalog}
                  value={scopes}
                  onChange={(value) => setValue('scopes', value)}
                  disabled={busy}
                />
              </fieldset>
              <fieldset className="agent-lifecycle-checks">
                <legend>Skills</legend>
                <SkillPicker
                  catalog={catalog}
                  value={skills}
                  onChange={(value) => setValue('skills', value)}
                  disabled={busy}
                />
              </fieldset>
            </div>
          )}
          {step !== 2 ? null : (
            <BotPolicy draft={draft} issues={policy.issues} setValue={setValue} />
          )}
          {step !== 3 ? null : (
            <>
              <dl className="bots__facts">
                <dt>Name</dt>
                <dd>{intent?.body.name ?? name}</dd>
                <dt>Event Gateway connection</dt>
                <dd>{intent?.botName ?? selected?.label ?? 'Unavailable'}</dd>
                <dt>
                  {intent?.body.event_worker_profile
                    ? 'Historical Event Worker Profile'
                    : intent?.body.profile
                      ? 'Historical Agent Profile'
                      : 'Agent setup'}
                </dt>
                <dd>
                  {intent?.profileName ?? SYSTEM_IMAGE_NAME}
                  {historicalRevision === undefined ? '' : ` · Version ${historicalRevision}`}
                </dd>
                <dt>{intent?.body.sandbox_profile ? 'Historical Sandbox Profile' : 'Sandbox'}</dt>
                <dd>
                  {intent?.body.sandbox_profile
                    ? `${intent.sandboxProfileName ?? intent.body.sandbox_profile.id} · Version ${intent.body.sandbox_profile.revision}`
                    : intent?.body.profile
                      ? 'Created from historical Agent setup'
                      : 'Created from inline Agent setup'}
                </dd>
                <dt>
                  {intent?.body.workspace_profile ? 'Historical Workspace Profile' : 'Workspace'}
                </dt>
                <dd>
                  {intent?.body.workspace_profile
                    ? `${intent.workspaceProfileName ?? intent.body.workspace_profile.id} · Version ${intent.body.workspace_profile.revision}`
                    : (intent?.body.repository?.url ?? repository.trim()) || 'Empty workspace'}
                </dd>
                <dt>Message access</dt>
                <dd>
                  {intent === undefined
                    ? draft.admission === 'mention'
                      ? 'Private chats and groups with a mention'
                      : draft.admission === 'allowlist'
                        ? 'Selected senders in private chats'
                        : 'Private chats only'
                    : 'Recovering the original message rules'}
                </dd>
                <dt>Automatic final answer</dt>
                <dd>{(intent?.body.reply.auto_final ?? draft.autoFinal) ? 'On' : 'Off'}</dd>
                <dt>Acknowledgement delay</dt>
                <dd>
                  {(intent?.body.reply.ack_after_ms ?? (policy.valid ? policy.value.ack : 0)) /
                    1000}{' '}
                  seconds
                </dd>
              </dl>
              <p>
                The consumer uses your account and the Agent setup shown above. Connect any selected
                services in NyxID so the Agent can use them when responding to messages.
              </p>
              {intent === undefined ? null : (
                <AsyncStatus as="p" live="polite">
                  Creation has not been confirmed. Recover the same request to avoid creating a
                  second consumer.
                </AsyncStatus>
              )}
            </>
          )}
          {failure === undefined ? null : <p role="alert">{failure}</p>}
          <footer className="bots__actions">
            <Button
              variant="ghost"
              disabled={busy || intent !== undefined || step === 0}
              onClick={() => setStep((current) => current - 1)}
            >
              Back
            </Button>
            {step < 3 ? (
              <Button type="submit" variant="primary" disabled={!authority.ready || !ready[step]}>
                Continue
              </Button>
            ) : (
              <Button
                type="submit"
                variant="primary"
                disabled={
                  !authority.ready || busy || (intent === undefined && !ready.every(Boolean))
                }
              >
                {busy
                  ? 'Creating consumer'
                  : intent === undefined
                    ? 'Create consumer'
                    : 'Recover creation'}
              </Button>
            )}
            {step < 3 ? null : (
              <AsyncStatus as="span" live="polite" className="bots__refresh-status">
                {intent !== undefined || busy
                  ? null
                  : (connectionProblem ??
                    (unconfirmed
                      ? 'The connection must be checked again before you can create the consumer.'
                      : null))}
              </AsyncStatus>
            )}
          </footer>
        </Form>
        {connectionTarget === undefined ? null : (
          <ConnectionWizard
            target={connectionTarget}
            presentation="dialog"
            dialogTitle="Connect services required by this Agent"
            onReady={() => {
              setConnectionTarget(undefined);
              setFailure('Connections verified. Select Create consumer again to continue.');
            }}
            onCancel={() => setConnectionTarget(undefined)}
          />
        )}
      </div>
    </section>
  );
}
