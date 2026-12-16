import { useSyncExternalStore } from 'react';
import type { FileSaveFailure } from '../../data/agentFiles/save';
import type { ToolCall } from '../model';
import { FileNavigationMemory } from '../files/useFileNavigation';

interface OperationObservation {
  readonly toolCalls: readonly ToolCall[];
  readonly activeRunId?: string;
  readonly historyLoaded: boolean;
}

interface FileSaveRecovery {
  readonly failure: FileSaveFailure;
  readonly openDraft: (opener: HTMLButtonElement) => void;
}

/** The retained conversation supplies Terminal output without another event subscription. */
export class AgentComputerObservation {
  constructor(
    readonly scope: {
      readonly client: object;
      readonly subject: string;
      readonly agentId?: string;
      readonly authEpoch?: number;
    },
    readonly openOperations?: (opener?: HTMLButtonElement) => void,
    private readonly closeComputer?: () => void,
    private readonly openFiles?: (opener: HTMLButtonElement) => void,
  ) {}
  readonly fileNavigation = new FileNavigationMemory();
  private value: OperationObservation | undefined;
  private readonly listeners = new Set<() => void>();
  private terminal: { readonly id: string; readonly revision: number } | undefined;
  private readonly terminalListeners = new Set<() => void>();
  private conversationFocus?: () => void;
  private readonly conversationListeners = new Set<() => void>();
  private fileRecovery?: FileSaveRecovery;
  private readonly fileRecoveryListeners = new Set<() => void>();
  readonly fileRecoverySnapshot = () => this.fileRecovery;
  readonly subscribeFileRecovery = (listener: () => void) => {
    this.fileRecoveryListeners.add(listener);
    return () => {
      this.fileRecoveryListeners.delete(listener);
    };
  };
  offerFileSaveRecovery(failure: FileSaveFailure, focusEditor: () => void) {
    const notice: FileSaveRecovery = {
      failure,
      openDraft: (opener) => {
        if (this.fileRecovery !== notice || !this.openFiles) return;
        this.openFiles(opener);
        focusEditor();
      },
    };
    this.fileRecovery = notice;
    for (const listener of this.fileRecoveryListeners) listener();
    return () => {
      if (this.fileRecovery !== notice) return;
      this.fileRecovery = undefined;
      for (const listener of this.fileRecoveryListeners) listener();
    };
  }
  readonly conversationSnapshot = () => this.conversationFocus;
  readonly subscribeConversation = (listener: () => void) => {
    this.conversationListeners.add(listener);
    return () => {
      this.conversationListeners.delete(listener);
    };
  };
  offerConversationFocus(focus: () => void) {
    this.conversationFocus = focus;
    for (const listener of this.conversationListeners) listener();
    return () => {
      if (this.conversationFocus !== focus) return;
      this.conversationFocus = undefined;
      for (const listener of this.conversationListeners) listener();
    };
  }
  readonly returnToConversation = () => {
    const focus = this.conversationFocus;
    if (!focus) return;
    this.closeComputer?.();
    requestAnimationFrame(() => {
      if (this.conversationFocus === focus) focus();
    });
  };
  readonly snapshot = () => this.value;
  readonly subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };
  readonly terminalSnapshot = () => this.terminal;
  readonly subscribeTerminal = (listener: () => void) => {
    this.terminalListeners.add(listener);
    return () => {
      this.terminalListeners.delete(listener);
    };
  };
  readonly selectTerminal = (id: string, opener?: HTMLButtonElement) => {
    this.terminal = { id, revision: (this.terminal?.revision ?? 0) + 1 };
    this.openOperations?.(opener);
    for (const listener of this.terminalListeners) listener();
  };
  publish(toolCalls: readonly ToolCall[] | undefined, activeRunId?: string, historyLoaded = true) {
    if (
      this.value?.toolCalls === toolCalls &&
      this.value?.activeRunId === activeRunId &&
      this.value?.historyLoaded === historyLoaded
    )
      return;
    this.value = toolCalls === undefined ? undefined : { toolCalls, activeRunId, historyLoaded };
    for (const listener of this.listeners) listener();
  }
}
const empty = () => undefined;
const idle = () => () => {};
export function useComputerObservation(observation?: AgentComputerObservation) {
  return useSyncExternalStore(observation?.subscribe ?? idle, observation?.snapshot ?? empty);
}
export function useFileSaveRecovery(observation?: AgentComputerObservation) {
  return useSyncExternalStore(
    observation?.subscribeFileRecovery ?? idle,
    observation?.fileRecoverySnapshot ?? empty,
  );
}
export function useTerminalSelection(observation?: AgentComputerObservation) {
  return useSyncExternalStore(
    observation?.subscribeTerminal ?? idle,
    observation?.terminalSnapshot ?? empty,
  );
}
export function useConversationReturn(observation?: AgentComputerObservation) {
  const focus = useSyncExternalStore(
    observation?.subscribeConversation ?? idle,
    observation?.conversationSnapshot ?? empty,
  );
  return focus ? observation?.returnToConversation : undefined;
}
