import {
  ChannelCreateRequestSchema,
  validateChannelUpdateProjection,
  ProtocolError,
  RoutingUpdateRequestSchema,
  SourceRequestSchema,
} from '@cma/client';
import type { Channel } from '../channelTypes';
import { segment } from '../client';
import type { RelayDiscovery } from '../RelayCapabilities';
import {
  agentId,
  agentIdError,
  channelNameError,
  providerSlugMessage,
  validateConnectorFields,
  writeJson,
} from './contracts/fields';
import { validateProfile } from './contracts/profile';
import { validateReplyFields } from './contracts/replies';
import { validateRelayAuthoring } from './contracts/sourceValidation';
import { validateAuthoringRules } from './contracts/grouping';
import { nodeCredentials, validateHmacCredentials } from './contracts/credentials';
import {
  defaultReplyIssue,
  initialRouting,
  routingIssues,
  routingRequest,
} from './contracts/routing';
import { automaticRepliesRequired, customExecutionRequest } from '../channelForm/customExecution';
import {
  channelDraft,
  channelCredentials,
  channelRequest,
  credentialsPatch,
  object,
  records,
  routingProjection,
  selectedDraft,
  text,
  validChannelModel,
  type EditorSection,
  type Fields,
} from '../channelForm/model';
import { fieldPointer, reconcileEntities, studioIssue } from './fieldRegistry';
import { canonical } from './contracts/sources';
import { studioSourceIssue, type StudioCapabilities } from './contracts/catalogue';
import type {
  ChannelFormValues,
  EntityPaths,
  IssueCode,
  PreparedSubmission,
  ReviewContext,
  StudioDraft,
  StudioIssue,
  ValidationScope,
} from './types';

type PreparedSave =
  | { readonly valid: true; readonly request: PreparedSubmission }
  | { readonly valid: false; readonly issues: readonly [StudioIssue, ...StudioIssue[]] };

type LegacyCompileInput = {
  kind: PreparedSubmission['kind'];
  values: ChannelFormValues;
  baseline?: Channel;
  section: EditorSection;
  discovery: RelayDiscovery;
  entities?: EntityPaths;
};

type Issues = Extract<PreparedSave, { valid: false }>;
type Projection = Issues | { valid: true; body: Fields };

function projectChannel(
  { kind, values, baseline, section, discovery }: LegacyCompileInput,
  entities: EntityPaths,
  step?: 'connect' | 'agent',
  capabilities?: StudioCapabilities,
): Projection {
  const { draft, routing, credentials } = values;
  const issues: StudioIssue[] = [];
  const add = (code: IssueCode, message: string) =>
    issues.push(studioIssue(message, entities, false, code));
  const check = (code: IssueCode, validate: () => unknown) => {
    try {
      validate();
    } catch (cause) {
      if (!(cause instanceof Error)) throw cause;
      add(code, cause instanceof ProtocolError ? 'Review the channel fields.' : cause.message);
    }
  };
  const previous = baseline ? channelDraft(baseline) : undefined;
  const create = baseline === undefined;
  let projected = previous ? selectedDraft(previous, draft, section) : draft;
  const projectedRouting = routingProjection(
    baseline?.definition.routing ? object(baseline.definition.routing) : initialRouting(),
    routing,
    section,
  );
  const connect = step !== 'agent';
  const behavior = step !== 'connect';
  if (kind === 'channel') {
    if (connect && (create || section.kind === 'channel')) {
      const name = text(projected.name).trim();
      const error = channelNameError(name);
      if (error) add('channel-name', `/name: ${error}`);
      projected = { ...projected, name };
    }
    if (behavior && create && !validChannelModel(object(object(projected.profile).model).model))
      add('agent-profile', '/profile/model/model: Enter a model (up to 512 bytes).');
  }
  if (kind === 'routing') {
    for (const { path, message } of routingIssues(projectedRouting, section))
      add('routing', `${path}: ${message}`);
    if (section.kind === 'channel') {
      const issue = defaultReplyIssue(projectedRouting, previous?.sources);
      if (issue) add('routing', `/routing/default_reply/source_id: ${issue}`);
    }
  }
  let selectedCredentials: Fields = {};
  if (kind === 'channel')
    check('credentials', () => {
      selectedCredentials = baseline
        ? nodeCredentials(credentials, section, projected)
        : channelCredentials(credentials, projected, true);
    });
  if (kind === 'channel') {
    const providerError =
      behavior && create && providerSlugMessage(object(projected.provider).slug);
    if (providerError) add('agent-provider', `/provider/slug: ${providerError}`);
    if (behavior && (create || (section.kind === 'consumer' && section.id === 'default'))) {
      check('agent-profile', () => validateProfile(projected, create));
      const provider = object(projected.provider);
      const target = object(provider.target);
      if (target.type === 'existing_agent') {
        const error = agentIdError(target.agent_id);
        if (error) add('agent-target', `/provider/target/agent_id: ${error}`);
        else
          projected = {
            ...projected,
            provider: { ...provider, target: { ...target, agent_id: agentId(target.agent_id) } },
          };
      }
    }
    if (
      behavior &&
      baseline?.definition.durable_custom_execution &&
      object(object(projected.provider).target).type === 'existing_agent' &&
      object(projected.reply).auto_final !== true &&
      canonical(projected.reply) !== canonical(previous?.reply)
    )
      add('replies', `/reply/auto_final: ${automaticRepliesRequired}`);
    if (connect) {
      if (capabilities) {
        const sourceIssue = studioSourceIssue(projected, previous, capabilities);
        if (sourceIssue) add('source-selection', sourceIssue);
      }
      check('source-fields', () => validateConnectorFields(projected));
      check('source-capability', () =>
        validateRelayAuthoring(
          discovery,
          behavior ? projected : { ...projected, reply: undefined },
          previous,
          selectedCredentials,
        ),
      );
      if (step === 'connect') {
        check('credentials', () => credentialsPatch(selectedCredentials, false));
        check('credentials', () =>
          validateHmacCredentials({ ...projected, reply: undefined }, selectedCredentials, true),
        );
        check('source-fields', () =>
          records(projected.sources).forEach((source) => SourceRequestSchema(source)),
        );
      }
    }
    if (behavior) {
      check('replies', () => validateReplyFields(projected, previous));
      check('grouping', () => validateAuthoringRules(discovery, projected, previous));
    }
  }
  const [first, ...rest] = issues;
  if (first) return { valid: false, issues: [first, ...rest] };
  let body: Fields = projected;
  if (step === 'agent') {
    check('credentials', () => {
      if (!text(selectedCredentials.agent_key))
        throw new Error('/credentials/agent_key: Enter the provider agent key.');
      validateHmacCredentials({ ...projected, sources: [] }, selectedCredentials, true);
    });
    check('replies', () => customExecutionRequest(discovery, projected));
  }
  if (!step) {
    const execution =
      kind === 'channel' && create
        ? (() => {
            let execution: Fields = {};
            check('replies', () => {
              execution = customExecutionRequest(discovery, projected);
            });
            return execution;
          })()
        : {};
    check('request-schema', () => {
      body =
        kind === 'routing'
          ? { expected_version: baseline?.version, routing: routingRequest(projectedRouting) }
          : { ...channelRequest(projected, selectedCredentials, baseline), ...execution };
      if (kind === 'channel') validateChannelBody(body, previous);
      else RoutingUpdateRequestSchema(body);
    });
  }
  const [failure, ...others] = issues;
  return failure ? { valid: false, issues: [failure, ...others] } : { valid: true, body };
}

export function prepareChannelSave(input: LegacyCompileInput): PreparedSave {
  return prepareProjection(input, input.entities ?? reconcileEntities(input.values));
}

function prepareProjection(
  input: LegacyCompileInput,
  currentEntities: EntityPaths,
  capabilities?: StudioCapabilities,
  context?: ReviewContext,
): PreparedSave {
  const { kind, values, baseline, section } = input;
  const projection = projectChannel(input, currentEntities, undefined, capabilities);
  if (!projection.valid) return projection;
  const record = baseline?.record_id ?? crypto.randomUUID();
  const body = baseline ? projection.body : { ...projection.body, record_id: record };
  const submittedEntities = reconcileEntities(
    {
      ...values,
      draft: kind === 'channel' ? body : values.draft,
      routing: kind === 'routing' ? object(body.routing) : values.routing,
    },
    values,
    currentEntities,
  );
  return {
    valid: true,
    request: Object.freeze({
      key: crypto.randomUUID(),
      body: JSON.stringify(body, writeJson),
      record,
      path: baseline
        ? `/v1/channels/${segment(baseline.channel_id)}${kind === 'routing' ? '/routing' : ''}`
        : '/v1/channels',
      method: baseline ? 'PUT' : 'POST',
      section: Object.freeze({ ...section }),
      kind,
      ...(context
        ? { context: Object.freeze({ ...context, baselineVersion: baseline?.version }) }
        : {}),
      entities: submittedEntities,
      managedAdmission:
        kind === 'channel' &&
        section.kind === 'channel' &&
        Boolean(body.connection_ref) &&
        body.connection_admission != null,
      credentialKeys: Object.freeze(
        Object.keys(object(body.credentials)).flatMap((key) =>
          key === 'hmac_secrets' ? ['hmac_secrets', 'replace_hmac'] : [key],
        ),
      ),
    }),
  };
}

function validateChannelBody(body: Fields, previous?: Fields) {
  if (!previous) {
    ChannelCreateRequestSchema(body);
    return;
  }
  // Saved fields can predate the current description. Validate the fields
  // this update authors and carry the saved remainder through verbatim.
  const saved = previous;
  validateChannelUpdateProjection(
    body,
    Object.keys(body).filter(
      (key) => key !== 'sources' && canonical(saved[key]) !== canonical(body[key]),
    ),
  );
  for (const source of records(body.sources)) {
    if (!records(saved.sources).some((old) => canonical(old) === canonical(source)))
      SourceRequestSchema(source);
  }
}

type StudioInput = Readonly<{
  draft: StudioDraft;
  baseline?: Channel;
  capabilities: StudioCapabilities;
  context: ReviewContext;
  entities: EntityPaths;
}>;

function studioInput(input: StudioInput, scope: ValidationScope): LegacyCompileInput | undefined {
  const { draft, baseline, capabilities, entities } = input;
  let section: EditorSection = { kind: 'channel' };
  if (scope.kind === 'create' || scope.kind === 'step') {
    if (baseline) return;
  } else {
    if (!baseline) return;
    if (scope.selection !== 'channel') {
      const path = fieldPointer({ entity: scope.selection, field: '' }, entities);
      const source = /^\/sources\/(\d+)$/.exec(path ?? '');
      const consumer = /^\/routing\/consumers\/(\d+)$/.exec(path ?? '');
      if (source && scope.kind === 'definition')
        section = { kind: 'producer', index: Number(source[1]) };
      else if (path === '/routing/default_consumer') section = { kind: 'consumer', id: 'default' };
      else if (consumer && scope.kind === 'routing') {
        const id = text(records(draft.routing.consumers)[Number(consumer[1])]?.id);
        if (!id) return;
        section = { kind: 'consumer', id };
      } else return;
    }
  }
  const managed = draft.sources.find((row) => row.kind === 'managed_telegram');
  const manual = draft.sources.flatMap((row) =>
    row.kind === 'manual' ? [row.source] : row.kind === 'retained' ? [row.wire] : [],
  );
  const values = {
    draft: {
      ...draft.definitions,
      schema_version: draft.definitions.schema_version ?? 1,
      name: draft.name,
      provider: {
        ...object(draft.definitions.provider),
        slug: draft.provider,
        target:
          draft.target?.type === 'existing_agent'
            ? { type: 'existing_agent', agent_id: draft.target.agentId }
            : draft.target && { type: 'profile' },
      },
      profile: draft.target?.type === 'profile' ? draft.target.profile : draft.definitions.profile,
      partition: draft.partition,
      reply: draft.reply,
      sources: manual,
      connection_ref: managed?.connectionRef,
      connection_admission: managed?.admission,
    },
    routing: draft.routing,
    credentials: draft.credentials,
  };
  return {
    kind: scope.kind === 'routing' ? 'routing' : 'channel',
    section,
    values,
    baseline,
    discovery: capabilities.gateway,
  };
}

function reviewFacts(definition: Fields) {
  const target = object(object(definition.provider).target);
  const reply = object(definition.reply);
  const sources = definition.connection_ref
    ? [{ type: 'managed_telegram', platform: 'telegram' }]
    : records(definition.sources).map((source) => ({
        type: text(source.type),
        ...(source.type === 'nyxid_relay' ? { platform: text(source.platform) } : {}),
      }));
  const sinks = records(reply.sinks).map((sink) => text(sink.type));
  return {
    name: text(definition.name),
    nameBytes: new TextEncoder().encode(text(definition.name)).length,
    sources,
    target:
      target.type === 'existing_agent'
        ? { type: 'existing_agent' as const, agentId: text(target.agent_id) }
        : { type: 'profile' as const },
    grouping: text(object(definition.partition).key),
    reply: {
      automatic:
        reply.auto_final === true &&
        (sinks.length > 0 || sources.some(({ type }) => type !== 'custom' && type !== 'github')),
      sinks,
    },
  };
}

function studioEntities(input: StudioInput): EntityPaths {
  const entities = { ...input.entities };
  let index = 0;
  for (const row of input.draft.sources) {
    if (row.kind === 'managed_telegram') entities['/connection_admission'] = row.entity;
    else entities[`/sources/${index++}`] = row.entity;
  }
  return Object.freeze(entities);
}

function unavailableScope(entities: EntityPaths): Issues {
  return {
    valid: false,
    issues: [
      studioIssue(
        'Select a channel or an attached editor section.',
        entities,
        false,
        'request-schema',
      ),
    ],
  };
}

export function validateChannel(input: StudioInput, scope: ValidationScope) {
  const entities = studioEntities(input);
  const compiled = studioInput({ ...input, entities }, scope);
  const result = compiled
    ? projectChannel(
        compiled,
        entities,
        scope.kind === 'step' ? scope.step : undefined,
        input.capabilities,
      )
    : unavailableScope(entities);
  const context = {
    ...input.context,
    record: input.baseline?.record_id,
    baselineVersion: input.baseline?.version,
  };
  if (!result.valid) return { ...result, context };
  return {
    valid: true as const,
    context,
    issues: [],
    review:
      scope.kind === 'step' || scope.kind === 'routing' ? undefined : reviewFacts(result.body),
  };
}

export function prepareStudioSave(
  input: StudioInput,
  scope: Exclude<ValidationScope, { kind: 'step' }>,
): PreparedSave {
  const entities = studioEntities(input);
  const compiled = studioInput({ ...input, entities }, scope);
  return compiled
    ? prepareProjection(compiled, entities, input.capabilities, input.context)
    : unavailableScope(entities);
}
