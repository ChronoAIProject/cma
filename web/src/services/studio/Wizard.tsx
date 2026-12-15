import { useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import {
  AdmissionPolicySchema,
  EventWorkerProfileSchema,
  PartitionRuleSchema,
  ReplyPolicySchema,
  ProtocolError,
  SourceRequestSchema,
} from '@cma/client';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { Button } from '../../ui/Button';
import { Form } from '../../ui/Form';
import { recoverFocus } from '../../ui/plate';
import { object, records, text, type Fields } from '../channelForm/model';
import { ValidationMessageScope } from './FieldIssues';
import type { useDefaultModel } from '../channelForm/defaultModel';
import type { useStudioForm } from './session';
import { AgentPanel, useStudioAgents } from './AgentPanel';
import { ConnectFields } from './ConnectPanel';
import type { Facts } from './ConnectionPanel';
import { HmacCredentialsScope } from './CredentialFields';
import { prepareStudioSave, validateChannel } from './compile';
import { authoredAckDelay } from './contracts/replies';
import { fieldLabel, fieldPointer } from './fieldRegistry';
import { revealInvalidField } from './StudioFields';
import { ReviewPanel as SetupReview } from './ReviewPanel';
import { errorField } from './IssueSummary';
import type {
  ChannelFormValues,
  EntityPaths,
  PreparedSubmission,
  SourceDraft,
  StudioDraft,
  StudioIssue,
} from './types';
import './Studio.css';

const steps = ['connect', 'agent', 'review'] as const;
type Step = (typeof steps)[number];
const titles = ['Connect a source', 'Choose an Agent and replies', 'Review channel configuration'];

function sourceDrafts(draft: Fields, entities: EntityPaths): SourceDraft[] {
  if (draft.connection_ref != null)
    return [
      {
        kind: 'managed_telegram',
        entity: entities['/connection_admission'] ?? entities['']!,
        connectionRef: text(draft.connection_ref),
        admission:
          draft.connection_admission == null
            ? undefined
            : AdmissionPolicySchema(draft.connection_admission),
      },
    ];
  return records(draft.sources).map((wire, index) => {
    const entity = entities[`/sources/${index}`]!;
    try {
      return { kind: 'manual', entity, source: { ...SourceRequestSchema(wire), ...wire } };
    } catch (error) {
      if (!(error instanceof ProtocolError)) throw error;
      return { kind: 'retained', entity, wire };
    }
  });
}

function authoringDraft(
  { draft, routing, credentials }: ChannelFormValues,
  entities: EntityPaths,
): StudioDraft {
  const provider = object(draft.provider);
  const target = object(provider.target);
  const raw = object(draft.profile);
  const reply = object(draft.reply);
  const profile = EventWorkerProfileSchema({
    ...raw,
    // The compiler reports the authored range error through the queue field reference.
    queue_lifetime_seconds: undefined,
    model: { ...object(raw.model), model: text(object(raw.model).model) },
  });
  return {
    name: text(draft.name),
    provider: text(provider.slug),
    target:
      target.type === 'existing_agent'
        ? { type: 'existing_agent', agentId: text(target.agent_id) }
        : { type: 'profile' },
    profile: { ...profile, ...raw, model: { ...object(raw.model), ...profile.model } },
    sources: sourceDrafts(draft, entities),
    partition: PartitionRuleSchema(draft.partition),
    // The compiler validates the delay in the Agent step and before submission.
    reply: {
      ...ReplyPolicySchema({ ...reply, ack_after_ms: 0 }),
      ack_after_ms: authoredAckDelay(reply.ack_after_ms),
    },
    routing,
    credentials,
    definitions: draft,
  };
}

function owningStep(pointer?: string): 'connect' | 'agent' {
  return pointer && /^\/(name|sources|connection_|credentials\/(?!agent_key))/.test(pointer)
    ? 'connect'
    : 'agent';
}

export function Wizard({
  channelForm,
  owner,
  active,
  facts,
  busy,
  pending,
  restored,
  privateFields,
  defaultModel,
  header,
  onCancel,
  onCreate,
  onEdit,
  onCredentials,
  feedback,
}: {
  channelForm: ReturnType<typeof useStudioForm>;
  owner: string;
  active: boolean;
  facts: Facts;
  busy: boolean;
  pending: boolean;
  restored: boolean;
  privateFields: boolean;
  defaultModel: ReturnType<typeof useDefaultModel>;
  header?: ReactNode;
  onCancel?: () => void;
  onCreate: (request: PreparedSubmission) => void;
  onEdit: (next: Fields) => void;
  onCredentials: (next: Fields) => void;
  feedback: ReactNode;
}) {
  const [step, setStep] = useState<Step>('connect');
  const [sourceIndex, selectSource] = useState(0);
  const rememberedSources = useRef(new Map<number, Map<string, Fields>>());
  const summaryId = useId();
  const [attempt, setAttempt] = useState(0);
  const [focus, setFocus] = useState<{ path: string; description: string; message: string }>();
  const heading = useRef<HTMLHeadingElement>(null);
  const summary = useRef<HTMLHeadingElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const { draft, credentials, routing, errors, issues } = channelForm;
  const target = object(object(draft.provider).target);
  const githubSource = records(draft.sources).find((source) => source.type === 'github');
  const agents = useStudioAgents(active && step !== 'connect' && target.type === 'existing_agent');
  const agentTitle =
    agents.read.status === 'ready'
      ? agents.read.value.items.find(({ id }) => id === target.agent_id)?.title
      : undefined;
  const entities = channelForm.entities();
  const gateway = facts.capabilities.gateway;
  const [lastGateway, setLastGateway] = useState(gateway);
  const [capabilityRevision, revision] = useState(0);
  if (lastGateway !== gateway) {
    setLastGateway(gateway);
    revision(capabilityRevision + 1);
  }

  function validation<T>(
    execute: (input: Parameters<typeof validateChannel>[0]) => T,
  ): T | { valid: false; issues: readonly StudioIssue[] } {
    try {
      return execute({
        draft: authoringDraft({ draft, credentials, routing }, entities),
        capabilities: facts.capabilities,
        context: {
          owner,
          authEpoch: 0,
          draftRevision: channelForm.revision(),
          capabilityRevision,
        },
        entities,
      });
    } catch (error) {
      if (!(error instanceof ProtocolError)) throw error;
      return {
        valid: false,
        issues: [
          {
            code: 'request-schema',
            severity: 'error',
            message: 'Review the configuration fields.',
          },
        ],
      };
    }
  }

  const visibleIssues = issues.map((issue) => ({
    ...issue,
    pointer: issue.field && fieldPointer(issue.field, entities),
  }));
  const review =
    step === 'review'
      ? validation((input) => validateChannel(input, { kind: 'create' }))
      : undefined;
  useLayoutEffect(() => {
    if (!active) return;
    const target = root.current && errorField(root.current, focus?.path);
    if (!target || !focus) {
      recoverFocus(heading.current);
      return;
    }
    revealInvalidField(target);
    const previous = target.getAttribute('aria-describedby');
    const descriptions = previous
      ?.split(/\s+/)
      .map((id) => target.ownerDocument.getElementById(id)?.textContent);
    const needsDescription = !descriptions?.some((text) => text?.includes(focus.message));
    if (needsDescription)
      target.setAttribute(
        'aria-describedby',
        [previous, focus.description].filter(Boolean).join(' '),
      );
    recoverFocus(target);
    if (!needsDescription) return;
    return () => {
      if (previous === null) target.removeAttribute('aria-describedby');
      else target.setAttribute('aria-describedby', previous);
    };
  }, [step, focus, active]);
  useLayoutEffect(() => {
    if (visibleIssues.length && !focus) recoverFocus(summary.current);
  }, [attempt, visibleIssues.length, focus]);

  function show(next: Step, issue?: { path: string; description: string; message: string }) {
    const source = issue?.path.match(/^\/sources\/(\d+)/)?.[1];
    if (source !== undefined) selectSource(Number(source));
    setFocus(issue);
    setStep(next);
  }
  function fail(issues: readonly StudioIssue[]) {
    channelForm.reportStudioIssues(issues);
    setFocus(undefined);
    setAttempt((current) => current + 1);
  }
  function advance() {
    if (busy || pending) return;
    if (step === 'review') {
      const result = validation((input) => prepareStudioSave(input, { kind: 'create' }));
      if (result.valid) onCreate(result.request);
      else fail(result.issues);
    } else {
      const result = validation((input) => validateChannel(input, { kind: 'step', step }));
      if (result.valid) {
        channelForm.reportStudioIssues([]);
        show(step === 'connect' ? 'agent' : 'review');
      } else fail(result.issues);
    }
  }
  const panel = {
    value: draft,
    onChange: onEdit,
    credentials: { value: credentials, onChange: onCredentials },
  };
  return (
    <Form
      className="studio-wizard"
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        advance();
      }}
    >
      <div className="studio-wizard__header">
        {header}
        <nav aria-label="Channel setup steps">
          <ol className="studio-steps">
            {steps.map((item, index) => (
              <li
                key={item}
                aria-current={item === step ? 'step' : undefined}
                data-complete={index < steps.indexOf(step) || undefined}
              >
                <span>{index + 1}</span>
                {item}
              </li>
            ))}
          </ol>
        </nav>
      </div>
      <div className="studio-wizard__body" ref={root}>
        <h2 tabIndex={-1} ref={heading}>
          {titles[steps.indexOf(step)]}
        </h2>
        {restored && <p>Draft restored. Review the configuration before creating the channel.</p>}
        {privateFields && (
          <p>Re-enter credentials to continue. Credentials aren’t stored in drafts.</p>
        )}
        {visibleIssues.length > 0 && (
          <section className="studio-issues" aria-labelledby={summaryId}>
            <h3 id={summaryId} ref={summary} tabIndex={-1}>
              {step === 'review'
                ? 'Review these issues before creating the channel'
                : 'Fix these fields to continue'}
            </h3>
            <ul>
              {visibleIssues.map(({ pointer, message }, index) => (
                <li key={index} id={summaryId + '-' + index}>
                  {pointer ? (
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() =>
                        show(owningStep(pointer), {
                          path: pointer,
                          description: summaryId + '-' + index,
                          message,
                        })
                      }
                    >
                      {fieldLabel(pointer)}: {message}
                    </Button>
                  ) : (
                    message
                  )}
                </li>
              ))}
            </ul>
          </section>
        )}
        <fieldset className="channel-form-section" disabled={pending || busy}>
          <ValidationMessageScope value={errors}>
            <HmacCredentialsScope draft={draft} value={credentials} create>
              {step === 'connect' ? (
                <ConnectFields
                  {...panel}
                  facts={facts}
                  sources={sourceDrafts(draft, entities)}
                  entity={entities['']!}
                  index={sourceIndex}
                  select={selectSource}
                  remembered={rememberedSources}
                />
              ) : step === 'agent' ? (
                <>
                  <AgentPanel
                    {...panel}
                    create
                    agents={agents}
                    onEditAccess={() => show('connect')}
                  />
                  {defaultModel.status === 'loading' && (
                    <AsyncStatus as="p" live="polite">
                      Loading deployment default…
                    </AsyncStatus>
                  )}
                  {['missing', 'unavailable'].includes(defaultModel.status) && (
                    <AsyncStatus as="div" live="polite">
                      Choose a model to continue.
                      <Button
                        variant="outline"
                        size="sm"
                        placement="studio-discovery-retry"
                        onClick={defaultModel.retry}
                      >
                        Retry default model
                      </Button>
                    </AsyncStatus>
                  )}
                </>
              ) : (
                review && (
                  <SetupReview
                    result={review}
                    agentTitle={agentTitle}
                    githubSource={githubSource}
                    githubName={facts.github.selected?.display_name}
                    onBack={show}
                  />
                )
              )}
            </HmacCredentialsScope>
          </ValidationMessageScope>
        </fieldset>
        {feedback}
        {pending && !busy && onCancel && (
          <Button variant="outline" onClick={onCancel}>
            Cancel
          </Button>
        )}
      </div>
      <div className="studio-wizard__footer">
        {step === 'connect' ? (
          <Button variant="outline" onClick={onCancel}>
            Cancel
          </Button>
        ) : (
          <Button
            variant="outline"
            disabled={pending || busy}
            onClick={() => show(step === 'agent' ? 'connect' : 'agent')}
          >
            Back
          </Button>
        )}
        <Button type="submit" variant="primary" disabled={pending || busy}>
          {step === 'review' ? (busy ? 'Creating channel…' : 'Create channel') : 'Next'}
        </Button>
      </div>
    </Form>
  );
}
