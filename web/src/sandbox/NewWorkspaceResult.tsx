import { useCommand } from '../data/command/useCommand';
import { createWorkspace } from '../data/workspaces/create';
import { CommandFeedback } from '../ui/CommandFeedback';

/**
 * The dialog for a new Workspace can close before the answer is known. The Sandbox page then shows
 * the open question, or the refusal, whichever of its tabs is open.
 */
export function NewWorkspaceResult({
  sandboxId,
  onCreated,
}: {
  readonly sandboxId: string;
  readonly onCreated: () => void;
}) {
  return <CommandFeedback command={useCommand(createWorkspace, sandboxId, onCreated)} />;
}
