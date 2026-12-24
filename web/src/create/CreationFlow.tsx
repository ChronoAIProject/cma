import type { CmaWebClient } from '../api/client';
import type { CreateAction } from '../ResourceActions';
import type { AppRoute } from '../routing/routes';
import { TaskHome } from './TaskHome';
import { Modal } from '../ui/Modal';
import { InlineWorkspaceCard } from './InlineWorkspaceCard';

export function CreationFlow({
  request,
  client,
  onClose,
  onCreated,
  canCreateSandbox,
  viewerId,
}: {
  readonly viewerId?: string;
  readonly request: CreateAction;
  readonly client: CmaWebClient;
  readonly onClose: () => void;
  readonly onCreated: (route: AppRoute) => void;
  readonly canCreateSandbox: boolean;
}) {
  if (request.kind === 'new_workspace')
    return (
      <InlineWorkspaceCard
        client={client}
        sandboxId={request.sandboxId}
        onClose={onClose}
        onCreated={(workspace) => onCreated({ kind: 'sandbox', sandboxId: workspace.sandboxId })}
      />
    );
  return (
    <Modal open presentation="task" title="New task" onClose={onClose}>
      <TaskHome
        client={client}
        viewerId={viewerId}
        workspaceId={'workspaceId' in request ? request.workspaceId : undefined}
        workspaceLabel={'workspaceId' in request ? request.workspaceLabel : undefined}
        sandboxId={'sandboxId' in request ? request.sandboxId : undefined}
        sandboxLabel={'sandboxId' in request ? request.sandboxLabel : undefined}
        canCreateSandbox={canCreateSandbox}
        onCreated={onCreated}
      />
    </Modal>
  );
}
