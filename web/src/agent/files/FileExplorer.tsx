import { useMemo } from 'react';
import type { AgentFilesClient } from '../../api/agentFiles';
import { useAgentFileReads } from '../../data/agentFiles/reads';
import type { FileChange } from '../fileChanges';
import type { FileNavigationMemory } from './useFileNavigation';
import { FileWorkspace } from './FileWorkspace';
import type { AgentComputerObservation } from '../environment/observation';

export interface FileExplorerProps {
  readonly initialDirectory?: string;
  readonly navigationMemory?: FileNavigationMemory;
  readonly observation?: AgentComputerObservation;
  readonly changes?: ReadonlyMap<string, FileChange>;
  readonly panel?: boolean;
  readonly embedded?: boolean;
  readonly active?: boolean;
  readonly filesVisible?: boolean;
  readonly retainSaveEditor?: boolean;
  readonly shared?: boolean;
  readonly runtimeVersion?: string;
  readonly incarnation?: string;
  readonly policyRevision?: number;
  readonly preserveListing?: boolean;
  readonly client: AgentFilesClient;
  readonly agentId: string;
  readonly viewerId?: string;
  readonly readOnly: boolean;
  readonly renameEnabled?: boolean;
  readonly onClose: () => void;
  readonly onAccessChanged?: (downloadMessage?: string) => void;
  readonly beginDownload?: () => (message: string) => void;
}

export function FileExplorer(props: FileExplorerProps) {
  const { client, agentId, viewerId, shared = false, runtimeVersion, incarnation } = props;
  const reads = useAgentFileReads(client, agentId, viewerId);
  const saveScope = useMemo(
    () => ({ client, agentId, viewerId, shared, runtimeVersion, incarnation }),
    [client, agentId, viewerId, shared, runtimeVersion, incarnation],
  );
  return (
    <FileWorkspace
      key={reads.key}
      {...props}
      active={props.active !== false && reads.ready}
      reads={reads}
      saveScope={saveScope}
    />
  );
}
