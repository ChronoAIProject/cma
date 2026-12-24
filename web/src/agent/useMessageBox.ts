import { useEffect, useLayoutEffect, useRef } from 'react';
import { messageDraft } from './attachments';
import type { AgentDraft } from './draft';
import type { InputMessages } from './live';
import type { MessageCommands } from './useAgentMessages';

/**
 * Lets the text of a message that was not sent go back into the message box, as long as that is
 * empty. Tells when the person has emptied it again.
 */
export function useMessageBox(
  messages: MessageCommands,
  draft: AgentDraft | undefined,
  /** The message whose text is in the box. */
  inBox: string | undefined,
): React.ComponentProps<typeof InputMessages>['box'] {
  const empty = draft?.content.trim() === '' && draft.attachments.length === 0;
  const current = useRef({ draft, empty });
  useLayoutEffect(() => {
    current.current = { draft, empty };
  });
  const { attachBox, boxEmptied } = messages;
  useLayoutEffect(
    () =>
      attachBox((text) => {
        const { draft, empty } = current.current;
        if (!draft || draft.recoveryBlocked || !empty) return false;
        const { content, attachments } = messageDraft(text);
        draft.setContent(content);
        draft.setAttachments(attachments);
        return true;
      }),
    [attachBox],
  );
  const abandoned = empty && inBox !== undefined;
  // After the text of a message has arrived, which the same event has put there.
  useEffect(() => {
    if (abandoned) boxEmptied();
  }, [abandoned, boxEmptied]);
  if (!draft || draft.recoveryBlocked) return 'none';
  return empty ? 'empty' : 'in-use';
}
