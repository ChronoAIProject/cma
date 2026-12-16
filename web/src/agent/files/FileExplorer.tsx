import type { AgentFilesClient } from '../../api/agentFiles';
import { useAgentFileReads } from '../../data/agentFiles/reads';
import type { FileChange } from '../fileChanges';
import type { FileNavigationMemory } from './useFileNavigation';
import { FileWorkspace } from './FileWorkspace';

export interface FileExplorerProps {
  readonly initialDirectory?: string;
  readonly navigationMemory?: FileNavigationMemory;
  readonly changes?: ReadonlyMap<string, FileChange>;
  readonly panel?: boolean;
  readonly embedded?: boolean;
  readonly active?: boolean;
  readonly concealed?: boolean;
  readonly preserveListing?: boolean;
  readonly client: AgentFilesClient;
  readonly agentId: string;
  readonly viewerId?: string;
  readonly readOnly: boolean;
  readonly writeRevoked?: boolean;
  readonly renameEnabled?: boolean;
  readonly onClose: () => void;
  readonly onAccessChanged?: (downloadMessage?: string) => void;
  readonly beginDownload?: () => (message: string) => void;
}

export function FileExplorer(props: FileExplorerProps) {
  const reads = useAgentFileReads(props.client, props.agentId, props.viewerId);
  return (
    <FileWorkspace
      key={reads.key}
      {...props}
      active={props.active !== false && reads.ready}
      concealed={props.concealed === true && reads.ready}
      reads={reads}
    />
  );
}
