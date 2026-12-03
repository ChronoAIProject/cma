import { useStore } from 'zustand';
import { createStore } from 'zustand/vanilla';
import type { CommandOptions } from '../api/client';

export interface PublisherFailure {
  readonly message: string;
  readonly field?: string;
  readonly uncertain: boolean;
  readonly conflict: boolean;
}

export type PublisherOperation<Result, Progress = never> = (
  options: CommandOptions,
  report: (progress: Progress) => void,
) => Promise<Result>;

export interface PublisherRequest<Result, Progress> {
  readonly operation: PublisherOperation<Result, Progress>;
  readonly key: string;
  readonly settle?: (outcome: { result: Result } | { failure: PublisherFailure }) => void;
}

export interface PublisherIntent<Result, Progress> extends PublisherRequest<Result, Progress> {
  readonly attempt: object;
  readonly failure?: PublisherFailure;
}

export function createPublisherIntents<Result, Progress = never>(owner: string | undefined) {
  type Intent = PublisherIntent<Result, Progress>;
  const store = createStore<ReadonlyMap<string, Intent>>(() => new Map());
  return {
    owner,
    useIntent: (key: string) => useStore(store, (intents) => intents.get(key)),
    read: (key: string) => store.getState().get(key),
    write: (key: string, intent: Intent | undefined) =>
      store.setState((current) => {
        const next = new Map(current);
        if (intent === undefined) next.delete(key);
        else next.set(key, intent);
        return next;
      }, true),
  };
}

export type PublisherIntents<Result, Progress> = ReturnType<
  typeof createPublisherIntents<Result, Progress>
>;
