import { AsyncStatus } from '../ui/AsyncStatus';
import { Badge } from '../ui/Badge';
import type { ChannelCreationState } from './channelLifecycle';

export function ChannelLifecycleStatus({
  state,
  needsAddressRecovery = false,
  stale,
  refreshing = false,
  compact = false,
}: {
  readonly state: ChannelCreationState;
  readonly needsAddressRecovery?: boolean;
  readonly stale: boolean;
  readonly refreshing?: boolean;
  readonly compact?: boolean;
}) {
  const label =
    state.kind === 'complete'
      ? 'Setup complete'
      : state.kind === 'incomplete'
        ? 'Creation incomplete'
        : state.kind === 'unconfirmed'
          ? 'Creation status unconfirmed'
          : 'Legacy record';
  if (compact) {
    if (state.kind === 'legacy' && !stale) return null;
    return (
      <Badge tone={!stale && state.kind === 'complete' ? 'neutral' : 'warning'} wrap>
        {label}
        {stale ? ' — status stale' : ''}
      </Badge>
    );
  }
  return (
    <AsyncStatus live="polite" className="channel-field-hint">
      {refreshing ? (
        <p>Refreshing channel status…</p>
      ) : (
        <>
          <p>
            {label}
            {stale ? ' — status stale; refresh required' : ''}
            {needsAddressRecovery ? ' — channel address unavailable' : ''}.
          </p>
          {stale || state.kind === 'incomplete' || state.kind === 'unconfirmed' ? (
            <p>
              Refresh to confirm this channel’s current setup. Editing, adding producers, sending
              and testing are paused. Your draft and any unconfirmed request are retained.
            </p>
          ) : null}
          {state.kind === 'complete' && !stale ? (
            <p>Creation is complete. Delivery and provider availability have not been checked.</p>
          ) : null}
          {needsAddressRecovery ? (
            <p>Recover the original channel address below to manage this record.</p>
          ) : null}
        </>
      )}
    </AsyncStatus>
  );
}
