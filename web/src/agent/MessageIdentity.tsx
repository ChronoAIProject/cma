import { useDeferredValue } from 'react';
import { AgentMascot } from '../brand/AgentMascot';
import type { User } from '../auth/types';

export type MessageUser = Pick<User, 'displayName' | 'handle'>;

export function messageAuthor(
  role: 'user' | 'assistant',
  user?: MessageUser,
  unknownUserName = 'You',
): string {
  return role === 'assistant'
    ? 'Chrono Agent'
    : user?.displayName?.trim() || user?.handle.trim() || unknownUserName;
}

export function AssistantAvatar({ continued }: { readonly continued?: boolean }) {
  const showArtwork = useDeferredValue(!continued, false);
  return (
    <span className="message__avatar" aria-hidden="true">
      {!continued && showArtwork ? (
        <AgentMascot visual={{ action: 'ready', label: 'Chrono Agent' }} size={32} decorative />
      ) : null}
    </span>
  );
}
