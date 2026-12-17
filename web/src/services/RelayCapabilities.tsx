import { AsyncStatus } from '../ui/AsyncStatus';
import { createContext, useContext, type ReactNode } from 'react';
import { Button } from '../ui/Button';
import actions from './ServiceActions.module.css';
import type { Denied, ServiceSession } from './client';
import { useGatewayCapabilities, type RelayDiscovery } from '../data/services/capabilities';
export type {
  AgentToolCapability,
  RelayAuthoringCapabilities,
  RelayDiscovery,
} from '../data/services/capabilities';

export const RelayCapabilitiesContext = createContext<RelayDiscovery>({ status: 'legacy' });
export const useRelayCapabilities = () => useContext(RelayCapabilitiesContext);

export function RelayCapabilitiesProvider({
  children,
  denied,
  session,
}: {
  readonly children: ReactNode;
  readonly denied: Denied;
  readonly session: ServiceSession;
}) {
  const discovery = useGatewayCapabilities(session, denied);
  return <RelayCapabilitiesContext value={discovery}>{children}</RelayCapabilitiesContext>;
}

export function RelayDiscoveryNotice() {
  const discovery = useRelayCapabilities();
  if (discovery.status === 'ready') return null;
  return (
    <AsyncStatus as="p" className={`channel-field-hint ${actions.retryNotice}`} live="polite">
      {discovery.status === 'loading'
        ? 'Checking available verification modes…'
        : 'Existing settings are retained. Raw-event verification needs capability confirmation from this gateway.'}
      {discovery.status === 'failed' && discovery.retry ? (
        <Button variant="outline" size="sm" onClick={discovery.retry}>
          Retry capability check
        </Button>
      ) : null}
    </AsyncStatus>
  );
}

export {
  modeUnavailable,
  nativeDiscordUnavailable,
  nativeDiscordProviderUnavailable,
  nativeLarkUnavailable,
  nativeWhatsappUnavailable,
} from './studio/contracts/capabilities';
