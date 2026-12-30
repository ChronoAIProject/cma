import { addIssue, throwFirst, type RuleIssue } from './issues';
import { object, records, strings, type Fields } from '../../channelForm/model';

export const maxMcpServerUrlBytes = 4096;
export const mcpServerUrlErrorMessage =
  'Enter an absolute HTTPS URL with a valid host (for example, https://tools.example/mcp).';
export const mcpServerUrlLengthErrorMessage = 'Enter an absolute HTTPS URL of at most 4,096 bytes.';

const forbiddenCharacters = /[\s\p{Cc}\\]/u;
const domainLabel = /^[a-z0-9](?:[a-z0-9_-]*[a-z0-9])?$/;

function validHostname(hostname: string): boolean {
  if (!hostname) return false;
  if (hostname.startsWith('[') && hostname.endsWith(']')) return true;
  const host = hostname.endsWith('.') ? hostname.slice(0, -1) : hostname;
  if (!host || host.length > 253) return false;
  return host
    .split('.')
    .every((label) => label.length >= 1 && label.length <= 63 && domainLabel.test(label));
}

export function mcpServerUrlError(value: unknown): string | undefined {
  if (typeof value !== 'string' || !value) return mcpServerUrlErrorMessage;
  if (utf8Bytes(value) > maxMcpServerUrlBytes) return mcpServerUrlLengthErrorMessage;
  if (!value.startsWith('https://') || forbiddenCharacters.test(value))
    return mcpServerUrlErrorMessage;
  const rest = value.slice('https://'.length);
  const authority = rest.split(/[/?#]/, 1)[0] ?? '';
  if (!authority || authority.startsWith('@')) return mcpServerUrlErrorMessage;
  try {
    const parsed = new URL(value);
    if (parsed.protocol !== 'https:' || !validHostname(parsed.hostname))
      return mcpServerUrlErrorMessage;
    return undefined;
  } catch {
    return mcpServerUrlErrorMessage;
  }
}

export function hasInvalidMcpServerUrl(profile: Fields): boolean {
  return records(object(profile.context).mcp_servers).some((server) =>
    Boolean(mcpServerUrlError(server.url)),
  );
}

function mcpServerIssues(draft: Fields) {
  const issues: RuleIssue[] = [];
  records(object(object(draft.profile).context).mcp_servers).forEach((server, index) =>
    addIssue(issues, `/profile/context/mcp_servers/${index}/url`, mcpServerUrlError(server.url)),
  );
  return issues;
}

/**
 * Required Event Worker Profile identifiers match `api/crates/cmaeg-core/src/profile.rs`
 * and `api/crates/cma-sandbox-ops/src/agent_skills.rs` (`safe_skill_id`).
 *
 * Surrounding-whitespace policy: leading and trailing Unicode `White_Space` is
 * strictly rejected rather than silently trimmed so edited values always match
 * the persisted bytes hashed into `profile_digest`.
 */
export const maxProfileNameBytes = 80;
export const maxServiceScopeBytes = 512;
export const maxSkillIdBytes = 64;
export const maxSkillVersionBytes = 128;
export const maxModelIdentifierBytes = 512;

export const skillIdPattern = '[A-Za-z0-9_-]{1,64}';
const skillIdRegex = /^[A-Za-z0-9_-]{1,64}$/;

const utf8Bytes = (value: string) => new TextEncoder().encode(value).length;
// Match Rust `char::is_whitespace()` (Unicode `White_Space`) identically across all code points.
const onlyWhitespace = /^\p{White_Space}+$/u;
const surroundingWhitespace = /^\p{White_Space}|\p{White_Space}$/u;

export const profileNameRequiredMessage =
  'Enter an agent configuration name (1 to 80 UTF-8 bytes, without leading or trailing whitespace).';
export const profileNameWhitespaceMessage =
  'Remove leading or trailing whitespace from the agent configuration name.';
export const profileNameLengthMessage =
  'Use an agent configuration name of at most 80 UTF-8 bytes.';

export const serviceScopeRequiredMessage =
  'Enter a service identifier (1 to 512 UTF-8 bytes, without leading or trailing whitespace).';
export const serviceScopeWhitespaceMessage =
  'Remove leading or trailing whitespace from the service identifier.';
export const serviceScopeLengthMessage = 'Use a service identifier of at most 512 UTF-8 bytes.';

export const skillIdRequiredMessage =
  'Enter a skill ID using 1 to 64 ASCII letters, digits, _ or -.';
export const skillIdWhitespaceMessage = 'Remove leading or trailing whitespace from the skill ID.';
export const skillIdLengthMessage =
  'Use a skill ID of at most 64 ASCII characters (letters, digits, _ or -).';
export const skillIdGrammarMessage =
  'Use 1 to 64 ASCII letters, digits, _ or - (no spaces, dots, or path separators).';

export const skillVersionBlankMessage = 'Enter a non-blank skill version, or leave it empty.';
export const skillVersionWhitespaceMessage =
  'Remove leading or trailing whitespace from the skill version.';
export const skillVersionLengthMessage = 'Use a skill version of at most 128 UTF-8 bytes.';

export const modelServiceRequiredMessage =
  'Enter a model service (1 to 512 UTF-8 bytes, without leading or trailing whitespace).';
export const modelServiceWhitespaceMessage =
  'Remove leading or trailing whitespace from the model service.';
export const modelServiceLengthMessage = 'Use a model service of at most 512 UTF-8 bytes.';

export const modelNameRequiredMessage =
  'Enter a model (1 to 512 UTF-8 bytes, without leading or trailing whitespace).';
export const modelNameWhitespaceMessage = 'Remove leading or trailing whitespace from the model.';
export const modelNameLengthMessage = 'Use a model of at most 512 UTF-8 bytes.';

function trimmedIdentifierError(
  value: unknown,
  maxBytes: number,
  messages: { required: string; whitespace: string; length: string },
): string | undefined {
  if (typeof value !== 'string' || value.length === 0 || onlyWhitespace.test(value))
    return messages.required;
  if (surroundingWhitespace.test(value)) return messages.whitespace;
  if (utf8Bytes(value) > maxBytes) return messages.length;
  return undefined;
}

export function profileNameError(value: unknown): string | undefined {
  return trimmedIdentifierError(value, maxProfileNameBytes, {
    required: profileNameRequiredMessage,
    whitespace: profileNameWhitespaceMessage,
    length: profileNameLengthMessage,
  });
}

export function serviceScopeError(value: unknown): string | undefined {
  return trimmedIdentifierError(value, maxServiceScopeBytes, {
    required: serviceScopeRequiredMessage,
    whitespace: serviceScopeWhitespaceMessage,
    length: serviceScopeLengthMessage,
  });
}

export function skillIdError(value: unknown): string | undefined {
  if (typeof value !== 'string' || value.length === 0 || onlyWhitespace.test(value))
    return skillIdRequiredMessage;
  if (surroundingWhitespace.test(value)) return skillIdWhitespaceMessage;
  if (utf8Bytes(value) > maxSkillIdBytes) return skillIdLengthMessage;
  if (!skillIdRegex.test(value)) return skillIdGrammarMessage;
  return undefined;
}

export function skillVersionError(value: unknown): string | undefined {
  if (value === undefined) return undefined;
  return trimmedIdentifierError(value, maxSkillVersionBytes, {
    required: skillVersionBlankMessage,
    whitespace: skillVersionWhitespaceMessage,
    length: skillVersionLengthMessage,
  });
}

export function modelServiceError(value: unknown): string | undefined {
  return trimmedIdentifierError(value, maxModelIdentifierBytes, {
    required: modelServiceRequiredMessage,
    whitespace: modelServiceWhitespaceMessage,
    length: modelServiceLengthMessage,
  });
}

export function modelNameError(value: unknown, allowEmpty = false): string | undefined {
  if (allowEmpty && (value === undefined || value === '')) return undefined;
  return trimmedIdentifierError(value, maxModelIdentifierBytes, {
    required: modelNameRequiredMessage,
    whitespace: modelNameWhitespaceMessage,
    length: modelNameLengthMessage,
  });
}

function profileIdentifierIssues(profile: Fields, create: boolean) {
  const issues: RuleIssue[] = [];
  const model = object(profile.model);
  const context = object(profile.context);
  addIssue(issues, '/profile/metadata/name', profileNameError(object(profile.metadata).name));
  addIssue(issues, '/profile/model/model', modelNameError(model.model, create));
  addIssue(issues, '/profile/model/service', modelServiceError(model.service));
  strings(object(profile.permission).service_scope).forEach((service, index) =>
    addIssue(issues, `/profile/permission/service_scope/${index}`, serviceScopeError(service)),
  );
  records(context.skills).forEach((skill, index) => {
    addIssue(issues, `/profile/context/skills/${index}/id`, skillIdError(skill.id));
    addIssue(issues, `/profile/context/skills/${index}/version`, skillVersionError(skill.version));
  });
  return issues;
}

export function hasInvalidProfile(profile: Fields, create = false): boolean {
  return profileIdentifierIssues(profile, create).length > 0 || hasInvalidMcpServerUrl(profile);
}

export function validateProfile(draft: Fields, create = false): void {
  throwFirst(profileIssues(draft, create));
}

export function queueLifetimeError(value: unknown): string | undefined {
  if (value === undefined) return;
  if (typeof value !== 'number' || !Number.isInteger(value) || value < 1 || value > 86400)
    return 'Enter a whole number from 1 to 86,400 seconds.';
}

export function profileIssues(draft: Fields, create: boolean) {
  const profile = object(draft.profile);
  const issues = [...profileIdentifierIssues(profile, create), ...mcpServerIssues(draft)];
  addIssue(
    issues,
    '/profile/queue_lifetime_seconds',
    queueLifetimeError(profile.queue_lifetime_seconds),
  );
  return issues;
}
