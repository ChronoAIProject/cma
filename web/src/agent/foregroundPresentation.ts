import { useState } from 'react';
import type { AgentSurfaceProps } from './AgentSurfaceProps';
import { stopUnavailable, type StopState } from './live';
import { composerInputAvailability } from './composerPresentation';
import { settingsApplyBlock } from './settingsApplyBlock';

type Controller = AgentSurfaceProps['controller'];
type Presentation = {
  readonly agentId: string;
  readonly viewerId: string | undefined;
  readonly epoch: number | undefined;
  readonly inputAvailability: Controller['inputAvailability'];
  readonly observed: Controller['progressObservation'];
  readonly stop: StopState;
};

export function useForegroundPresentation(
  props: AgentSurfaceProps,
  readOnly: boolean,
  connected: boolean,
  adaptInput?: (input: Controller['inputAvailability']) => Controller['inputAvailability'],
) {
  const { agentId, viewerId, controller, recheckingDeliveries, accessAuthorized, accessUncertain } =
    props;
  const epoch = props.firstSendContext?.authEpoch;
  const input = composerInputAvailability(
    controller.inputAvailability,
    readOnly,
    accessUncertain === true,
    connected,
  );
  const inputAvailability = adaptInput?.(input) ?? input;
  const state = controller.state;
  const pausedNotice =
    state.status === 'ready'
      ? state.conversation.livePausedNotice === null
        ? undefined
        : (state.conversation.livePausedNotice ?? state.detail.pausedNotice)
      : undefined;
  const controlReady =
    controller.controlBaselineReady ??
    (state.status === 'ready' && !state.historyLoading && !state.historyUnavailable);
  const [previous, setPrevious] = useState<Presentation>();
  const retained =
    previous?.agentId === agentId && previous.viewerId === viewerId && previous.epoch === epoch
      ? previous
      : undefined;
  const observed = controller.progressObservation;
  const stop = accessUncertain
    ? stopUnavailable('checking-access')
    : readOnly
      ? stopUnavailable('denied')
      : controller.stop;
  const checking =
    retained !== undefined && controller.state.status === 'ready' && recheckingDeliveries === true;
  const settingsBlock =
    state.status === 'ready'
      ? settingsApplyBlock(
          state.detail.status,
          state.conversation.activeRunId !== undefined,
          !checking && (controller.pending !== undefined || !controlReady),
        )
      : undefined;
  if (checking) return { ...retained, controlReady, pausedNotice, settingsBlock, checking: true };
  if (accessAuthorized && !readOnly && controller.state.status === 'ready') {
    if (
      !retained ||
      retained.inputAvailability.allowed !== inputAvailability.allowed ||
      retained.inputAvailability.notice !== inputAvailability.notice ||
      retained.observed?.sandbox !== observed?.sandbox ||
      retained.observed?.stale !== observed?.stale ||
      retained.observed?.observedAt !== observed?.observedAt ||
      retained.stop !== stop
    ) {
      setPrevious({ agentId, viewerId, epoch, inputAvailability, observed, stop });
    }
  } else if (previous) {
    setPrevious(undefined);
  }
  return {
    checking: false,
    controlReady,
    pausedNotice,
    settingsBlock,
    inputAvailability,
    observed,
    stop,
  };
}
