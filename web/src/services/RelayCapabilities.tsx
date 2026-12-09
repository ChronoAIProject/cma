import { AsyncStatus } from '../ui/AsyncStatus';
import { createContext, useContext, type ReactNode } from 'react';
import { Button } from '../ui/Button';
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

export function modeUnavailable(
  discovery: RelayDiscovery,
  platform: string,
  mode: string,
): string | undefined {
  if (discovery.authoring) {
    const available = discovery.authoring.platforms
      .find((v) => v.id === platform)
      ?.verification_modes.find((v) => v.id === mode);
    if (!available) return 'This gateway does not advertise this verification mode.';
    if (!available.writes_enabled) return 'New writes for this mode are disabled on this gateway.';
    return undefined;
  }
  if (mode !== 'raw_event') return undefined;
  return discovery.status === 'loading'
    ? 'Checking gateway support…'
    : 'This gateway has not confirmed support for new raw-event verification writes.';
}

export function RelayDiscoveryNotice() {
  const discovery = useRelayCapabilities();
  if (discovery.status === 'ready') return null;
  return (
    <AsyncStatus as="p" className="channel-field-hint" live="polite">
      {discovery.status === 'loading'
        ? 'Checking available verification modes…'
        : 'Existing settings are retained. Raw-event verification needs capability confirmation from this gateway.'}
      {discovery.status === 'failed' && discovery.retry ? (
        <Button onClick={discovery.retry}>Retry capability check</Button>
      ) : null}
    </AsyncStatus>
  );
}

/** Native authoring and automatic intake are distinct, explicitly advertised gates. */
export function nativeDiscordUnavailable(
  discovery: RelayDiscovery,
  automatic = true,
): string | undefined {
  if (discovery.authoring?.native_discord_writes_enabled !== true)
    return discovery.status === 'loading'
      ? 'Checking direct Discord support…'
      : 'This gateway has not enabled direct Discord authoring.';
  if (
    automatic &&
    (discovery.authoring.native_discord_auto_activation_enabled !== true ||
      discovery.authoring.multi_consumer_writes_enabled !== true)
  )
    return 'This gateway has not enabled automatic activation for new direct Discord channels.';
  return undefined;
}

/** Additive discovery: older gateways still enforce eligibility when saving. */
export function nativeDiscordProviderUnavailable(
  discovery: RelayDiscovery,
  provider: string,
): string | undefined {
  const supported = discovery.authoring?.response_recovery_providers;
  if (!provider || supported == null || supported.includes(provider)) return undefined;
  return `${provider} does not support reconnecting to interrupted Discord responses on this gateway yet. Choose another agent provider before creating a direct Discord channel.`;
}

export function nativeWhatsappUnavailable(
  discovery: RelayDiscovery,
  automatic = true,
): string | undefined {
  if (discovery.authoring?.native_whatsapp_writes_enabled !== true)
    return discovery.status === 'loading'
      ? 'Checking direct WhatsApp support…'
      : 'This gateway has not enabled direct WhatsApp setup.';
  if (automatic && discovery.authoring.native_whatsapp_auto_activation_enabled !== true)
    return 'This gateway has not enabled message delivery for new direct WhatsApp producers.';
  return undefined;
}

export function nativeLarkUnavailable(
  discovery: RelayDiscovery,
  intake = true,
): string | undefined {
  if (discovery.authoring?.native_lark_writes_enabled !== true)
    return discovery.status === 'loading'
      ? 'Checking direct Lark / Feishu support…'
      : 'This gateway has not enabled direct Lark / Feishu setup.';
  if (intake && discovery.authoring.native_lark_intake_enabled !== true)
    return 'This gateway has not enabled message delivery for new direct Lark / Feishu producers.';
  return undefined;
}
