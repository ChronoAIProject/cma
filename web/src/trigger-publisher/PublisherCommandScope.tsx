import { createContext, useContext, useMemo, type ReactNode } from 'react';
import type { TriggerDocument } from '@cma/client';
import { createPublisherIntents } from '../state/publisherCommands';

export interface WizardResult {
  readonly document: TriggerDocument;
  readonly published: boolean;
  readonly savedStep?: number;
  readonly sourceAdded?: boolean;
}

export interface WizardProgress {
  readonly document: TriggerDocument;
  readonly sourceSaved?: boolean;
}

export interface PlacementResult {
  readonly document: TriggerDocument;
  readonly added?: boolean;
}

function createScope(owner: string) {
  return {
    owner,
    wizard: createPublisherIntents<WizardResult, WizardProgress>(owner),
    placement: createPublisherIntents<PlacementResult, TriggerDocument>(owner),
  };
}

const PublisherScope = createContext<ReturnType<typeof createScope> | undefined>(undefined);

export function PublisherCommandProvider({
  owner,
  children,
}: {
  readonly owner: string;
  readonly children: ReactNode;
}) {
  const scope = useMemo(() => createScope(owner), [owner]);
  return <PublisherScope value={scope}>{children}</PublisherScope>;
}

export function usePublisherCommandScope(owner: string) {
  const scope = useContext(PublisherScope);
  return scope?.owner === owner ? scope : undefined;
}
