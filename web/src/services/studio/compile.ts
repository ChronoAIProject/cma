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
import { nodeCredentials } from './contracts/credentials';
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
  object,
  records,
  routingProjection,
  selectedDraft,
  text,
  validChannelModel,
  type EditorSection,
  type Fields,
} from '../channelForm/model';
import { reconcileEntities, studioIssue } from './fieldRegistry';
import { canonical } from './contracts/sources';
import type { ChannelFormValues, EntityPaths, PreparedSubmission, StudioIssue } from './types';

type PreparedSave =
  | { readonly valid: true; readonly request: PreparedSubmission }
  | { readonly valid: false; readonly issues: readonly [StudioIssue, ...StudioIssue[]] };

export function prepareChannelSave({
  kind,
  values,
  baseline,
  section,
  discovery,
  entities,
}: {
  kind: PreparedSubmission['kind'];
  values: ChannelFormValues;
  baseline?: Channel;
  section: EditorSection;
  discovery: RelayDiscovery;
  entities?: EntityPaths;
}): PreparedSave {
  const { draft, routing, credentials } = values;
  const currentEntities = entities ?? reconcileEntities(values);
  const invalid = (first: string, rest: readonly string[] = []): PreparedSave => ({
    valid: false,
    issues: [
      studioIssue(first, currentEntities),
      ...rest.map((message) => studioIssue(message, currentEntities)),
    ],
  });
  const previous = baseline ? channelDraft(baseline) : undefined;
  const create = baseline === undefined;
  let projected = previous ? selectedDraft(previous, draft, section) : draft;
  const projectedRouting = routingProjection(
    baseline?.definition.routing ? object(baseline.definition.routing) : initialRouting(),
    routing,
    section,
  );
  const messages: string[] = [];
  const check = (validate: () => void) => {
    try {
      validate();
    } catch (cause) {
      messages.push(cause instanceof Error ? cause.message : 'Review the channel fields.');
    }
  };
  if (kind === 'channel') {
    if (create || section.kind === 'channel') {
      const name = text(projected.name).trim();
      const error = channelNameError(name);
      if (error) messages.push(`/name: ${error}`);
      projected = { ...projected, name };
    }
    if (create && !validChannelModel(object(object(projected.profile).model).model))
      messages.push('/profile/model/model: Enter a model (up to 512 bytes).');
  }
  if (kind === 'routing') {
    for (const { path, message } of routingIssues(projectedRouting, section))
      messages.push(`${path}: ${message}`);
    if (section.kind === 'channel') {
      const issue = defaultReplyIssue(projectedRouting, previous?.sources);
      if (issue) messages.push(`/routing/default_reply/source_id: ${issue}`);
    }
  }
  let selectedCredentials: Fields = {};
  if (kind === 'channel')
    check(() => {
      selectedCredentials = baseline
        ? nodeCredentials(credentials, section, projected)
        : channelCredentials(credentials, projected, true);
    });
  if (kind === 'channel') {
    const providerError = create && providerSlugMessage(object(projected.provider).slug);
    if (providerError) messages.push(`/provider/slug: ${providerError}`);
    if (create || (section.kind === 'consumer' && section.id === 'default')) {
      check(() => validateProfile(projected, create));
      const provider = object(projected.provider);
      const target = object(provider.target);
      if (target.type === 'existing_agent') {
        const error = agentIdError(target.agent_id);
        if (error) messages.push(`/provider/target/agent_id: ${error}`);
        else
          projected = {
            ...projected,
            provider: { ...provider, target: { ...target, agent_id: agentId(target.agent_id) } },
          };
      }
    }
    if (
      baseline?.definition.durable_custom_execution &&
      object(object(projected.provider).target).type === 'existing_agent' &&
      object(projected.reply).auto_final !== true &&
      canonical(projected.reply) !== canonical(previous?.reply)
    )
      messages.push(`/reply/auto_final: ${automaticRepliesRequired}`);
    check(() => validateConnectorFields(projected));
    check(() => validateReplyFields(projected, previous));
    check(() => validateRelayAuthoring(discovery, projected, previous, selectedCredentials));
    check(() => validateAuthoringRules(discovery, projected, previous));
  }
  const [first, ...rest] = messages;
  if (first !== undefined) return invalid(first, rest);
  const record = baseline?.record_id ?? crypto.randomUUID();
  try {
    const body: Fields =
      kind === 'routing'
        ? {
            expected_version: baseline?.version,
            routing: routingRequest(projectedRouting),
          }
        : {
            ...channelRequest(projected, selectedCredentials, baseline, record),
            ...(!baseline ? customExecutionRequest(discovery, projected) : {}),
          };
    if (kind === 'channel') validateChannelBody(body, previous);
    else RoutingUpdateRequestSchema(body);
    const submittedEntities = reconcileEntities(
      { ...values, draft: projected, routing: projectedRouting },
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
  } catch (cause) {
    return invalid(
      cause instanceof ProtocolError
        ? 'Review the channel fields.'
        : cause instanceof Error
          ? cause.message
          : 'Review the channel fields.',
    );
  }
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
