import { canonical } from './contracts/sources';
import { object, records, type Fields } from '../channelForm/model';
import type {
  ChannelFormValues,
  EntityKey,
  EntityPaths,
  FieldRef,
  IssueCode,
  PreparedSubmission,
  StudioIssue,
} from './types';

const labels: Record<string, string> = {
  name: 'Channel name',
  agent_id: 'Agent ID',
  pointer: 'Attachment list path',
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
  if (path === '/profile/queue_lifetime_seconds') return 'Maximum wait';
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
  if (!pointerSegments(path)) return { message: 'Review the channel fields.' };
  return { path, message: match[2]!, label: fieldLabel(path) };
}

export function fieldLabel(path: string): string {
  const hmac = /^\/credentials\/hmac_secrets\/(\d+)\/(key_id|secret)$/.exec(path);
  const sinkHmac = /^\/reply\/sinks\/(\d+)\/hmac_key_id$/.exec(path);
  const profileField = profileFieldLabel(path);
  const routingRule = routingRuleLabel(path);
  return hmac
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
}

const newEntityKey = () => crypto.randomUUID() as EntityKey;
const rowPaths = [
  '/sources',
  '/reply/sinks',
  '/routing/rules',
  '/routing/consumers',
  '/credentials/hmac_secrets',
];
const indexedPath =
  /^\/(sources|reply\/sinks|routing\/(?:rules|consumers)|credentials\/hmac_secrets)\/([0-9]+)(?:\/|$)/;

export function formWireFields(values: ChannelFormValues): Fields {
  return { ...values.draft, routing: values.routing, credentials: values.credentials };
}

const reserved = new Set(['__proto__', 'constructor', 'prototype']);

export function pointerSegments(pointer: string): string[] | undefined {
  if (!pointer.startsWith('/')) return;
  const segments = pointer.slice(1).split('/');
  if (segments.some((segment) => /~(?![01])/.test(segment))) return;
  const decoded = segments.map((segment) => segment.replaceAll('~1', '/').replaceAll('~0', '~'));
  if (decoded.some((segment) => !segment || reserved.has(segment) || segment.includes('.'))) return;
  return decoded;
}

export function valueAt(value: unknown, pointer: string): unknown {
  return pointerSegments(pointer)?.reduce<unknown>((parent, key) => {
    if (parent && typeof parent === 'object' && Object.hasOwn(parent, key))
      return (parent as Fields)[key];
  }, value);
}

function sourceIdentity(source: Fields) {
  switch (source.type) {
    case 'telegram':
    case 'discord':
      return [source.type, source.bot_id];
    case 'native_lark': {
      const { region, app_id, tenant_key, bot_open_id } = object(source.identity);
      return [source.type, region, app_id, tenant_key, bot_open_id];
    }
    case 'whatsapp':
      return [source.type, source.app_id, source.waba_id, source.phone_number_id];
    case 'nyxid_relay':
      return [source.type, source.platform, source.issuer, source.key_id, source.bot_id];
    case 'github':
      return [source.type, source.app_ref];
    default:
      return [source.type];
  }
}

/** Form updates retain references to untouched rows before RHF copies the values. */
export function reconcileEntities(
  values: ChannelFormValues,
  previous?: ChannelFormValues,
  prior: EntityPaths = {},
): EntityPaths {
  const current = formWireFields(values);
  const old = previous && formWireFields(previous);
  const paths: Record<string, EntityKey> = { '': prior[''] ?? newEntityKey() };
  if (
    typeof current.connection_ref === 'string' &&
    current.connection_ref &&
    current.connection_admission != null
  ) {
    paths['/connection_admission'] =
      (current.connection_ref === old?.connection_ref && prior['/connection_admission']) ||
      newEntityKey();
  }
  for (const path of rowPaths) {
    const rows = records(valueAt(current, path));
    const before =
      path === '/sources' && current.connection_ref !== old?.connection_ref
        ? []
        : records(valueAt(old, path));
    const unmatched = new Set(before.keys());
    const positions = rows.map((row) => {
      const exact = before.findIndex(
        (candidate, index) =>
          unmatched.has(index) && (candidate === row || canonical(candidate) === canonical(row)),
      );
      unmatched.delete(exact);
      return exact;
    });
    rows.forEach((row, index) => {
      const samePosition =
        rows.length === before.length &&
        !positions.includes(index) &&
        row.type === before[index]?.type &&
        (path !== '/routing/consumers' || row.id === before[index]?.id) &&
        (path !== '/sources' ||
          canonical(sourceIdentity(row)) === canonical(sourceIdentity(before[index]!)));
      const position = positions[index] === -1 && samePosition ? index : positions[index];
      paths[`${path}/${index}`] = prior[`${path}/${position}`] ?? newEntityKey();
    });
  }
  return Object.freeze(paths);
}

export function fieldRef(pointer: string, entities: EntityPaths): FieldRef | undefined {
  if (!pointerSegments(pointer)) return;
  const indexed = indexedPath.exec(pointer);
  const path = indexed
    ? `/${indexed[1]}/${indexed[2]}`
    : /^\/connection_admission(?:\/|$)/.test(pointer) && entities['/connection_admission']
      ? '/connection_admission'
      : '';
  const entity = entities[path];
  return entity ? { entity, field: pointer.slice(path.length) } : undefined;
}

export function fieldPointer(field: FieldRef, entities: EntityPaths): string | undefined {
  const entry = Object.entries(entities).find(([, entity]) => field.entity === entity);
  return entry && (entry[0] + field.field || undefined);
}

export function studioIssue(
  error: string,
  entities: EntityPaths,
  managedAdmission = false,
  code: IssueCode = 'server-refusal',
): StudioIssue {
  const { path, message } = fieldError(error);
  const pointer = managedAdmission
    ? path?.replace(/^\/sources\/0\/admission(?=\/|$)/, '/connection_admission')
    : path;
  return {
    code,
    severity: 'error',
    message,
    field: pointer ? fieldRef(pointer, entities) : undefined,
  };
}

export function submissionIssue(
  error: string,
  submission: Pick<PreparedSubmission, 'entities' | 'managedAdmission'>,
) {
  return studioIssue(error, submission.entities, submission.managedAdmission);
}

export function issueMessage(issue: StudioIssue, entities: EntityPaths): string {
  const pointer = issue.field && fieldPointer(issue.field, entities);
  return pointer ? `${pointer}: ${issue.message}` : issue.message;
}
