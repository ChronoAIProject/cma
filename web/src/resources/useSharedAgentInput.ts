import { useEffect, useState, useSyncExternalStore } from 'react';
import { useCurrentInput, type ConversationState } from '../agent';
import { usePageFocused } from '../data/pageFocus';
import { isEmpty, SharedAgentInput } from './SharedAgentInput';
import type { SharedAgentPage } from './openSharedAgentMessages';

/** The message box of a shared Agent, and the messages that left it and are not settled yet. */
export function useSharedAgentInput(
  {
    web,
    client,
    agentId,
    viewerId,
    ...access
  }: Omit<SharedAgentPage, 'restore' | 'onRecordUnreadable'>,
  /** The latest check of the access, and whether it allows to write and to attach files. */
  checked:
    { readonly mayWrite: boolean; readonly mayAttach: boolean; readonly proof: object } | undefined,
  conversation: ConversationState | undefined,
) {
  const create = () => new SharedAgentInput({ web, client, agentId, viewerId }, access);
  const [input, setInput] = useState(create);
  const { viewer } = input;
  if (
    viewer.web !== web ||
    viewer.client !== client ||
    viewer.agentId !== agentId ||
    viewer.viewerId !== viewerId
  )
    setInput(create());
  useEffect(() => () => input.close(), [input]);
  const visible = usePageFocused();
  const { mayWrite, mayAttach, proof } = { ...checked };
  useEffect(() => input.update({ visible, mayWrite, mayAttach, conversation }, access));
  useEffect(() => {
    if (proof) input.connect();
  }, [input, proof]);
  const { box, messages, error, foreign } = useSyncExternalStore(input.subscribe, input.snapshot);
  const { setContent, setAttachments, setMessage, begin, send, act } = input;
  return {
    draft: { ...box, setContent, setAttachments, setMessage },
    boxInUse: !isEmpty(box),
    messages: useCurrentInput(messages),
    error,
    foreign,
    begin,
    send,
    act,
  };
}
