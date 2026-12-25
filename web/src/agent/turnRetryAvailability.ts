import type { AgentController } from './controllerTypes';
import type { AgentDraft } from './draft';
import { mayStart } from './live';

export function turnRetryAvailable(
  controller: AgentController,
  authorized: boolean,
  draft?: AgentDraft,
  actionsBusy = false,
): boolean {
  return (
    authorized &&
    controller.state.status === 'ready' &&
    !controller.state.historyLoading &&
    !controller.state.historyUnavailable &&
    controller.inputAvailability.allowed &&
    controller.controlBaselineReady !== false &&
    !actionsBusy &&
    !draft?.recoveryBlocked &&
    controller.pending === undefined &&
    !controller.pendingControl &&
    !controller.listUnreadable &&
    !mayStart(controller.input)
  );
}
