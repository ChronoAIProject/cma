import { useEffect, useId } from 'react';
import { useQuery } from '@tanstack/react-query';
import {
  ServiceError,
  serviceRequest,
  type Denied,
  type ServiceSession,
} from '../../services/client';
import { useQuerySession } from '../queryIdentity';
import { isServiceDenial } from './adapter';

import type {
  AgentToolCapability,
  RelayAuthoringCapabilities,
  RelayDiscovery,
} from '../../services/studio/contracts/capabilities';
export type {
  AgentToolCapability,
  RelayAuthoringCapabilities,
  RelayDiscovery,
} from '../../services/studio/contracts/capabilities';

interface CapabilityView {
  readonly source_features?: unknown;
  readonly platforms?: readonly {
    readonly id: string;
    readonly connection_methods: readonly string[];
  }[];
  readonly relay_authoring?: RelayAuthoringCapabilities | null;
  readonly agent_tools?: readonly AgentToolCapability[] | null;
}
function describeCapabilities(value: CapabilityView): RelayDiscovery {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return { status: 'failed' };
  return {
    status: value.relay_authoring ? 'ready' : 'legacy',
    authoring: value.relay_authoring ?? undefined,
    managedTelegramSetup:
      Array.isArray(value.platforms) &&
      value.platforms.some(
        (platform) =>
          platform?.id === 'telegram' &&
          Array.isArray(platform.connection_methods) &&
          platform.connection_methods.includes('managed_create'),
      ),
    agentTools: value.agent_tools ?? undefined,
    sourceFeatures:
      Array.isArray(value.source_features) &&
      value.source_features.every(
        (feature: unknown) =>
          typeof feature === 'string' && feature.length > 0 && feature.trim() === feature,
      )
        ? value.source_features
        : undefined,
  };
}

export function useGatewayCapabilities(session: ServiceSession, denied: Denied): RelayDiscovery {
  const instance = useId();
  const authority = useQuerySession();
  const enabled =
    authority.ready && (authority.subject === undefined || authority.subject === session.subject);
  const query = useQuery({
    queryKey: [
      session.subject,
      'event-gateway',
      'capabilities',
      authority.epoch,
      [...session.permissions].sort(),
      instance,
    ],
    enabled,
    queryFn: async ({ signal }) => {
      // Ignore the first StrictMode subscription if it was disposed before commit.
      await Promise.resolve();
      signal.throwIfAborted();
      const value = await serviceRequest<CapabilityView>(
        'event-gateway',
        '/v1/channel-capabilities',
        {
          signal: AbortSignal.any([signal, AbortSignal.timeout(15_000)]),
        },
      );
      return describeCapabilities(value);
    },
    gcTime: 0,
    staleTime: Infinity,
    retry: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });
  const denial = isServiceDenial(query.error) ? query.error.status : undefined;
  useEffect(() => {
    if (enabled && denial !== undefined) denied(denial);
  }, [enabled, denial, denied]);
  const retry = () => {
    if (enabled) void query.refetch({ cancelRefetch: false });
  };
  if (!enabled || query.isFetching || query.isPending) return { status: 'loading', retry };
  if (query.isError) {
    return {
      status:
        query.error instanceof ServiceError && query.error.status === 404 ? 'legacy' : 'failed',
      retry,
    };
  }
  return { ...query.data, retry };
}
