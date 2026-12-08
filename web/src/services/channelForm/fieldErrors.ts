const labels: Record<string, string> = {
  name: 'Channel name',
  slug: 'Provider',
  issuer: 'NyxID issuer',
  key_id: 'Signing key ID',
  bot_id: 'Bot ID',
  bot_username: 'Bot username',
  app_id: 'App ID',
  tenant_key: 'Tenant key',
  bot_open_id: 'Bot open ID',
  separate_app: 'Separate webhook confirmation',
  ack_after_ms: 'Acknowledgement delay',
  thread_contract: 'Thread following',
};
const ruleWhenLabels: Record<string, string> = {
  sources: 'Source IDs',
  kinds: 'Activity kinds',
  chats: 'Chat IDs',
  senders: 'Sender IDs',
  event_types: 'Event types',
  event_sources: 'Event origins',
};

function routingRuleLabel(path: string): string | undefined {
  if (path === '/routing/rules') return 'Routing rules';
  if (path === '/routing/max_targets') return 'Maximum consumers per event';
  const defaultTargets = /^\/routing\/default_targets(?:\/(\d+))?$/.exec(path);
  if (defaultTargets) {
    return defaultTargets[1] !== undefined
      ? `Default consumer IDs ${Number(defaultTargets[1]) + 1}`
      : 'Default consumer IDs';
  }
  const id = /^\/routing\/rules\/(\d+)\/id$/.exec(path);
  if (id) return `Rule ${Number(id[1]) + 1} ID`;
  const targets = /^\/routing\/rules\/(\d+)\/targets(?:\/(\d+))?$/.exec(path);
  if (targets) {
    const base = `Rule ${Number(targets[1]) + 1} target IDs`;
    return targets[2] !== undefined ? `${base} ${Number(targets[2]) + 1}` : base;
  }
  const when =
    /^\/routing\/rules\/(\d+)\/when\/(sources|kinds|chats|senders|event_types|event_sources)(?:\/(\d+))?$/.exec(
      path,
    );
  if (when) {
    const base = `Rule ${Number(when[1]) + 1} ${ruleWhenLabels[when[2]!]!}`;
    return when[2] !== 'kinds' && when[3] !== undefined ? `${base} ${Number(when[3]) + 1}` : base;
  }
  return undefined;
}

function profileFieldLabel(path: string): string | undefined {
  if (path === '/profile/metadata/name') return 'Agent configuration name';
  if (path === '/profile/metadata/owner/subject') return 'Owner subject';
  if (path === '/profile/model/model') return 'Model';
  if (path === '/profile/model/service') return 'Model service';
  if (path === '/profile/permission/service_scope') return 'Service scope';
  const scope = /^\/profile\/permission\/service_scope\/(\d+)$/.exec(path);
  if (scope) return `Service scope ${Number(scope[1]) + 1}`;
  if (path === '/profile/context/skills') return 'Skills';
  const skill = /^\/profile\/context\/skills\/(\d+)\/(id|version)$/.exec(path);
  if (skill) return `Skill ${Number(skill[1]) + 1} ${skill[2] === 'id' ? 'ID' : 'version'}`;
  const mcpUrl = /^\/profile\/context\/mcp_servers\/(\d+)\/url$/.exec(path);
  if (mcpUrl) return `Server ${Number(mcpUrl[1]) + 1} URL`;
  return undefined;
}

export function fieldError(error: string) {
  const match = /^(\/[^\s:]*):\s*(.*)$/s.exec(error);
  if (!match) return { message: error };
  const path = match[1]!;
  const hmac = /^\/credentials\/hmac_secrets\/(\d+)\/(key_id|secret)$/.exec(path);
  const sinkHmac = /^\/reply\/sinks\/(\d+)\/hmac_key_id$/.exec(path);
  const profileField = profileFieldLabel(path);
  const routingRule = routingRuleLabel(path);
  const label = hmac
    ? `HMAC ${Number(hmac[1]) + 1} ${hmac[2] === 'secret' ? 'secret' : 'key ID'}`
    : sinkHmac
      ? `Destination ${Number(sinkHmac[1]) + 1} HMAC key ID`
      : profileField
        ? profileField
        : routingRule
          ? routingRule
          : /^\/routing\/(?:default_consumer|consumers\/\d+)\/name$/.test(path)
            ? 'Consumer name'
            : /^\/routing\/(?:default_consumer|consumers\/\d+)\/label$/.test(path)
              ? 'Reply display name'
              : /\/auth\/key_id$/.test(path)
                ? 'HMAC key ID'
                : (labels[path.split('/').at(-1)!] ?? 'Channel settings');
  return { path, message: match[2]!, label };
}
