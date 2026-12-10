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
