import type { ChannelActivityEvent } from './useChannelActivity';
import { partitionRefusal } from './partitionRecovery';

export function activityRefusal(code?: string | null) {
  if (!code) return undefined;
  switch (code) {
    case 'event_expired_before_start':
      return 'The event expired before the Agent started.';
    case 'verified_sender_context_unavailable':
      return 'The sender could not be verified for this request.';
    default:
      return partitionRefusal(code) ?? 'Refusal reason unknown.';
  }
}

export function activityLabel(event: ChannelActivityEvent): string {
  if (event.kind === 'event') {
    switch (event.event_type) {
      case 'cma.message.updated.v1':
        return 'Message edited';
      case 'cma.message.deleted.v1':
        return 'Message deleted';
      case 'cma.message.reaction.updated.v1':
        return 'Reaction updated';
    }
  }
  switch (event.kind) {
    case 'message':
      return 'Message received';
    case 'interaction':
      return 'Interaction received';
    case 'command':
      return 'Command received';
    default:
      return 'Event received';
  }
}

export function activityActor(event: ChannelActivityEvent): string {
  switch (event.actor.kind) {
    case 'human':
      return 'Participant';
    case 'bot':
      return 'Bot';
    case 'system':
      return 'System';
    default:
      return 'Actor not reported';
  }
}
