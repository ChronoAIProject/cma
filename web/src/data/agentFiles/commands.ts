import { useSessionMutation } from '../command';

export interface FileCommand {
  readonly action: (signal: AbortSignal) => Promise<void>;
  readonly lifetime: AbortSignal;
  readonly download: boolean;
}

export function useAgentFileCommand() {
  return useSessionMutation({
    send: ({ action, lifetime }: FileCommand, { signal }) => {
      const request = AbortSignal.any([lifetime, signal]);
      request.throwIfAborted();
      return action(request);
    },
  });
}
