import { Button } from '../../ui/Button';
import { IconCheckOutline14 } from '../../ui/icons';
import { partitionKeys } from './contracts/grouping';
import type { validateChannel } from './compile';
import type { ConnectionChoice } from './contracts/catalogue';
import { strings, text, type Fields } from '../channelForm/model';
import { githubScope } from './WebhookFields';

export const platformNames = {
  discord: 'Discord',
  telegram: 'Telegram',
  lark: 'Lark',
  whatsapp: 'WhatsApp',
  feishu: 'Feishu',
  slack: 'Slack',
  custom: 'Custom webhook',
  github: 'GitHub App',
};

export function sourceLabel(source: { type: string; platform?: string }) {
  if (source.type === 'managed_telegram') return 'Telegram · Managed';
  if (source.type === 'native_lark') return 'Lark / Feishu · Direct';
  const platform = source.type === 'nyxid_relay' ? source.platform : source.type;
  const label = Object.entries(platformNames).find(([key]) => key === platform)?.[1] ?? source.type;
  return source.type === 'nyxid_relay' ? `${label} · Relay` : label;
}

export function choicePlatform(choice: ConnectionChoice) {
  if (choice.type === 'managed_telegram') return 'telegram';
  if (choice.type === 'native_lark') return 'lark';
  return choice.type === 'nyxid_relay' ? choice.platform : choice.type;
}

export function ReviewPanel({
  result,
  agentTitle,
  githubSource,
  githubName,
  onBack,
}: {
  result: ReturnType<typeof validateChannel> | { valid: false };
  agentTitle?: string;
  githubSource?: Fields;
  githubName?: string;
  onBack: (step: 'connect' | 'agent') => void;
}) {
  const facts = result.valid ? result.review : undefined;
  const source = facts?.sources
    .map((source) =>
      source.type === 'github' && githubSource
        ? githubName || text(githubSource.app_ref) || sourceLabel(source)
        : sourceLabel(source),
    )
    .join(', ');
  const agent =
    facts?.target.type === 'existing_agent'
      ? agentTitle || facts.target.agentId
      : 'Dedicated Agent';
  const scope = githubSource && githubScope(githubSource);
  const filters = githubSource && [
    ['Installations', scope?.installations || 'None'],
    ['Repositories', scope?.repositories || 'None'],
    ['Excluded repositories', scope?.excludedRepositories || 'None'],
    ['Events', strings(githubSource.events).join(', ')],
    ['Actions', strings(githubSource.actions).join(', ')],
  ];
  const reply = facts?.reply.automatic ? 'Automatic final replies' : 'No automatic reply';
  const pipeline = [
    ['Source', source],
    ['Agent', agent],
    ['Reply', reply],
  ];
  return (
    <>
      {facts && (
        <dl className="studio-pipeline" aria-label="Delivery pipeline">
          {pipeline.map(([label, value]) => (
            <div key={label}>
              <dt>{label}</dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
      )}
      <section className="studio-readiness" data-ready={Boolean(facts)}>
        {facts && <IconCheckOutline14 />}
        <div>
          <h3>{facts ? 'Configuration ready' : 'Configuration needs attention'}</h3>
          <p>
            {facts
              ? 'Required fields and configuration rules passed. Delivery can be tested after creation.'
              : 'Review the fields that need attention before creating the channel.'}
          </p>
        </div>
      </section>
      {facts && (
        <dl className="studio-review-details">
          <div>
            <dt>Channel name</dt>
            <dd>{facts.name}</dd>
          </div>
          <div>
            <dt>Sources</dt>
            <dd>{source}</dd>
          </div>
          {filters?.map(([label, value]) => (
            <div key={label}>
              <dt>{label}</dt>
              <dd>{value}</dd>
            </div>
          ))}
          <div>
            <dt>Agent target</dt>
            <dd>{agent}</dd>
          </div>
          <div>
            <dt>Grouping</dt>
            <dd>
              {partitionKeys.find(({ value }) => value === facts.grouping)?.label ?? facts.grouping}
            </dd>
          </div>
          <div>
            <dt>Replies</dt>
            <dd>{reply}</dd>
          </div>
        </dl>
      )}
      <div className="service-actions">
        <Button onClick={() => onBack('connect')}>Edit connection</Button>
        <Button onClick={() => onBack('agent')}>Edit Agent and replies</Button>
      </div>
    </>
  );
}
