import type { ConsoleProps } from './ConsoleTypes';
import { CmaReadScope, useCmaClient } from './api/context';
import { useIdentityUncertain } from './auth/identity';
import { OwnerViewsProvider } from './resources/retainedOwnerViews';
import { AgentInventoryRefreshProvider } from './resources/AgentInventoryRefresh';
import { useDeletionNoticeReconciliation } from './useDeletionNoticeReconciliation';
import { ConsoleContent } from './ConsoleContent';
import { PublisherCommandProvider } from './trigger-publisher/PublisherCommandScope';
import { useConfirmedRetirement } from './agent/retiredPresentation';

export function Console(props: ConsoleProps) {
  const { client, settlements, selectedRetired } = useDeletionNoticeReconciliation(
    useCmaClient(),
    props.user.id,
    props.authEpoch ?? 0,
    !useIdentityUncertain(),
    props.route.kind === 'agent' ? props.route.agentId : undefined,
  );
  const retirement = useConfirmedRetirement(client, selectedRetired);
  return (
    <CmaReadScope client={client}>
      <OwnerViewsProvider key={props.user.id} viewerId={props.user.id}>
        <AgentInventoryRefreshProvider>
          <PublisherCommandProvider owner={props.user.id}>
            <ConsoleContent {...props} settlements={settlements} {...retirement} />
          </PublisherCommandProvider>
        </AgentInventoryRefreshProvider>
      </OwnerViewsProvider>
    </CmaReadScope>
  );
}
