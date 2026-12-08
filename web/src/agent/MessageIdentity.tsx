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
  return (
    <span
      className="message__avatar"
      data-continued={continued ? '' : undefined}
      aria-hidden="true"
    >
      {continued ? null : (
        <AgentMascot visual={{ action: 'ready', label: 'Chrono Agent' }} size={32} decorative />
      )}
    </span>
  );
}
