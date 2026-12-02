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

export interface RelayAuthoringCapabilities {
  readonly custom_durable_execution_enabled?: boolean | null;
  readonly response_recovery_providers?: readonly string[] | null;
  readonly native_lark_writes_enabled?: boolean | null;
  readonly native_lark_intake_enabled?: boolean | null;
  readonly native_lark_controls_enabled?: boolean | null;
  readonly native_lark_forms_enabled?: boolean | null;
  readonly native_whatsapp_forms_enabled?: boolean | null;
  readonly native_whatsapp_message_events_enabled?: boolean | null;
  readonly native_whatsapp_flow_writes_enabled?: boolean | null;
  readonly native_whatsapp_writes_enabled?: boolean | null;
  readonly native_whatsapp_groups_writes_enabled?: boolean | null;
  readonly native_whatsapp_auto_activation_enabled?: boolean | null;
  readonly native_telegram_message_events_enabled?: boolean | null;
  readonly native_telegram_member_joins_enabled?: boolean | null;
  readonly relay_telegram_member_joins_enabled?: boolean | null;
  readonly native_discord_thread_history_enabled?: boolean | null;
  readonly native_telegram_topic_lifecycle_enabled?: boolean | null;
  readonly native_telegram_topic_creation_enabled?: boolean | null;
  readonly native_telegram_general_topic_lifecycle_enabled?: boolean | null;
  readonly native_discord_thread_lifecycle_enabled?: boolean | null;
  readonly native_discord_conversation_history_enabled?: boolean | null;
  readonly native_lark_conversation_history_enabled?: boolean | null;
  readonly native_discord_reactions_enabled?: boolean | null;
  readonly native_discord_writes_enabled?: boolean | null;
  readonly native_discord_auto_activation_enabled?: boolean | null;
  readonly native_discord_capacity?: number | null;
  readonly dynamic_sources_writes_enabled: boolean;
  readonly relay_raw_verification_writes_enabled: boolean;
  readonly lark_resource_writes_enabled?: boolean | null;
  readonly lark_message_effects_writes_enabled?: boolean | null;
  readonly outbound_messages_writes_enabled?: boolean | null;
  readonly native_media_writes_enabled?: boolean | null;
  readonly multi_consumer_writes_enabled: boolean;
  readonly native_bot_mentions_writes_enabled: boolean;
  readonly thread_contract_writes_enabled: boolean;
  readonly platforms: readonly {
    readonly id: string;
    readonly label: string;
    readonly verification_modes: readonly {
      readonly id: string;
      readonly writes_enabled: boolean;
    }[];
  }[];
}
export interface RelayDiscovery {
  readonly status: 'loading' | 'ready' | 'legacy' | 'failed';
  readonly authoring?: RelayAuthoringCapabilities;
  readonly managedTelegramSetup?: boolean;
  readonly agentTools?: readonly AgentToolCapability[];
  readonly sourceFeatures?: readonly string[];
  readonly retry?: () => void;
}
export interface AgentToolCapability {
  readonly name: string;
  readonly description: string;
  readonly read_only: boolean;
  readonly destructive: boolean;
  readonly idempotent: boolean;
  readonly open_world: boolean;
}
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
