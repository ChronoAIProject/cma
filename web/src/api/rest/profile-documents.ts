import type * as Wire from '@cma/client';
import type {
  AgentProfileContent,
  ProfileContents,
  ProfileDocument,
  ProfileEditorClient,
  ProfileRevision,
  ProfileSummary,
} from '../../profiles/client';
import { agentContent, type ContentDecoder } from './profile-content';

function profileSummary(value: Wire.ProfileDocument<unknown>): ProfileSummary {
  return {
    id: value.id,
    owner: value.owner,
    name: value.name,
    description: value.description,
    visibility: value.visibility,
    forkedFrom: value.forked_from,
    usesCount: value.uses_count,
    draftVersion: value.draft_version,
    createdAt: value.created_at,
    updatedAt: value.updated_at,
    retiredAt: value.retired_at,
    latestRevision:
      value.latest_revision === undefined
        ? undefined
        : {
            revision: value.latest_revision.revision,
            digest: value.latest_revision.digest,
            publishedAt: value.latest_revision.published_at,
          },
  };
}

function profileDocument<WireContent, Content>(
  value: Wire.ProfileDocument<WireContent>,
  decode: (value: WireContent) => Content,
): ProfileDocument<Content> {
  return {
    ...profileSummary(value),
    draft: decode(value.draft),
    ...(value.availability === undefined
      ? {}
      : {
          availability: {
            warmupEnabled: value.availability.warmup_enabled,
            warmupCount: value.availability.warmup_count,
            alwaysKeepAlive: value.availability.always_keep_alive,
          },
        }),
  };
}

export function profileRevision<WireContent, Content>(
  value: Wire.ProfileRevision<WireContent>,
  decode: (value: WireContent) => Content,
): ProfileRevision<Content> {
  return {
    profileId: value.profile_id,
    revision: value.revision,
    digest: value.digest,
    publishedAt: value.published_at,
    content: decode(value.content),
  };
}

export function profileReader<Kind extends Wire.ProfileKind>(
  resource: Wire.Profiles<Kind>,
  decode: ContentDecoder<Wire.ProfileContents[Kind], ProfileContents[Kind]>,
): Pick<ProfileEditorClient<ProfileContents[Kind]>, 'readProfile'> {
  return {
    readProfile: async (id, options) => profileDocument(await resource.read(id, options), decode),
  };
}

export function agentProfileAuthoring(
  resource: Wire.Profiles<'agent'>,
): ProfileEditorClient<AgentProfileContent> {
  return {
    ...profileReader(resource, agentContent.decode),
    createProfile: async (input, options) =>
      profileDocument(
        await resource.create(
          {
            name: input.name,
            description: input.description,
            content: agentContent.encode(input.content),
          },
          options,
        ),
        agentContent.decode,
      ),
    publishProfile: async (id, input, options) =>
      profileRevision(
        await resource.publish(id, { draft_version: input.draftVersion }, options),
        agentContent.decode,
      ),
  };
}
