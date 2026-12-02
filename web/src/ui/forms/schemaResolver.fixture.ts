import { triggerContent } from '../../api-client/trigger-authoring/types';
import {
  ChannelCreateRequestSchema,
  ChannelUpdateRequestSchema,
} from '../../api-client/cmaeg/types/channels';
import { blankContent } from '../../trigger-publisher/model';
import { channelRequest, newChannelDraft, object } from '../../services/channelForm/model';

export const triggerValues = () =>
  triggerContent({
    ...blankContent(),
    presentation: {
      ...blankContent().presentation,
      title: 'Example Trigger',
    },
    quick_messages: [
      { name: 'First', description: 'First description', text: 'First message' },
      { name: 'Second', description: 'Second description', text: 'Second message' },
    ],
  });

export function channelValues() {
  const draft = newChannelDraft('fixture-owner');
  const profile = object(draft.profile);
  draft.name = 'Example Channel';
  draft.profile = { ...profile, model: { ...object(profile.model), model: 'gpt-6' } };
  draft.sources = [
    { type: 'telegram', bot_id: 'first', admission: { type: 'all' } },
    { type: 'telegram', bot_id: 'second', admission: { type: 'all' } },
  ];
  return ChannelCreateRequestSchema(channelRequest(draft, { agent_key: 'fixture-value' }));
}

export const channelUpdateValues = () =>
  ChannelUpdateRequestSchema({ ...channelValues(), expected_version: 1 });
