import { useEffect, useState, useSyncExternalStore } from 'react';
import { useCurrentInput, type ConversationState } from '../agent';
import { isEmpty, SharedAgentInput } from './SharedAgentInput';
import type { SharedAgentPage } from './SharedAgentMessages';

/** The message box of a shared Agent, and the messages that left it and are not settled yet. */
export function useSharedAgentInput(
  { web, client, agentId, viewerId, ...access }: Omit<SharedAgentPage, 'restore'>,
  /** The latest check of the access, and whether it allows to write. */
  checked: { readonly mayWrite: boolean; readonly proof: object } | undefined,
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
  useEffect(() => input.update({ mayWrite: checked?.mayWrite, conversation }, access));
  const proof = checked?.proof;
  useEffect(() => {
    if (proof) input.connect();
  }, [input, proof]);
  const { box, messages, error } = useSyncExternalStore(input.subscribe, input.snapshot);
  const { setContent, setAttachments, send, act } = input;
  return {
    draft: { ...box, setContent, setAttachments },
    boxInUse: !isEmpty(box),
    messages: useCurrentInput(messages),
    error,
    send,
    act,
  };
}
