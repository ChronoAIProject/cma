import type { Channel } from '../channelTypes';
import { segment } from '../client';
import type { RelayDiscovery } from '../RelayCapabilities';
import { channelNameError } from './ChannelPolicyFields';
import { providerSlugMessage, validateConnectorFields } from './connectorValidation';
import { validateProfile } from './profileIdentifiers';
import { validateReplyFields } from './replyValidation';
import { validateRelayAuthoring } from './relayAuthoring';
import { validateAuthoringRules } from './authoringRules';
import { nodeCredentials } from './NodeFields';
import { initialRouting, routingRequest } from './RoutingFields';
import { customExecutionRequest } from './customExecution';
import {
  channelDraft,
  channelCredentials,
  channelRequest,
  object,
  routingProjection,
  selectedDraft,
  text,
  validChannelModel,
  type EditorSection,
  type Fields,
} from './model';
import type { PendingChannelSave } from './ChannelSaveFeedback';
import type { ChannelFormValues } from './formState';

type PreparedSave =
  | { readonly valid: true; readonly request: PendingChannelSave }
  | { readonly valid: false; readonly messages: readonly [string, ...string[]] };

export function prepareChannelSave({
  kind,
  values,
  baseline,
  section,
  discovery,
}: {
  kind: PendingChannelSave['kind'];
  values: ChannelFormValues;
  baseline?: Channel;
  section: EditorSection;
  discovery: RelayDiscovery;
}): PreparedSave {
  const { draft, routing, credentials } = values;
  const previous = baseline ? channelDraft(baseline) : undefined;
  const create = baseline === undefined;
  let projected = previous ? selectedDraft(previous, draft, section) : draft;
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
  let selectedCredentials: Fields = {};
  check(() => {
    selectedCredentials = baseline
      ? nodeCredentials(credentials, section, projected)
      : channelCredentials(credentials, projected, true);
  });
  if (kind === 'channel') {
    const providerError = create && providerSlugMessage(object(projected.provider).slug);
    if (providerError) messages.push(`/provider/slug: ${providerError}`);
    if (create || (section.kind === 'consumer' && section.id === 'default'))
      check(() => validateProfile(projected, create));
    check(() => validateConnectorFields(projected));
    check(() => validateReplyFields(projected, previous));
    check(() => validateRelayAuthoring(discovery, projected, previous, selectedCredentials));
    check(() => validateAuthoringRules(discovery, projected, previous));
  }
  const [first, ...rest] = messages;
  if (first !== undefined) return { valid: false, messages: [first, ...rest] };
  const record = baseline?.record_id ?? crypto.randomUUID();
  try {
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
    return {
      valid: true,
      request: {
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
      },
    };
  } catch (cause) {
    return {
      valid: false,
      messages: [cause instanceof Error ? cause.message : 'Review the channel fields.'],
    };
  }
}
