import { useState } from 'react';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { Button } from '../../ui/Button';
import actions from '../ServiceActions.module.css';
import type { Channel } from '../channelTypes';
import type { ChannelSelection } from '../channelTopology';
import { configurationPreview, routingPreview, type DraftPreview } from './configurationPreview';

function JsonCard({ title, context, value }: { title: string; context: string; value: unknown }) {
  const [status, setStatus] = useState('');
  const preview = JSON.stringify(value, null, 2);

  async function copy() {
    try {
      await navigator.clipboard.writeText(preview);
      setStatus('Redacted JSON copied.');
    } catch {
      setStatus('Could not copy. Select the JSON to copy it manually.');
    }
  }

  return (
    <section className="studio-drawer__json" aria-label={title}>
      <h3>{title}</h3>
      <p>{context} · Read-only · Credentials and private fields omitted</p>
      <pre>{preview}</pre>
      <Button
        variant="outline"
        size="sm"
        placement={actions.copyPlacement}
        onClick={() => void copy()}
      >
        Copy redacted JSON
      </Button>
      <AsyncStatus as="p" live="polite" className={status ? undefined : 'sr-only'}>
        {status}
      </AsyncStatus>
    </section>
  );
}

export function SavedJson({
  channel,
  selection,
  draft,
}: {
  channel: Channel;
  selection: ChannelSelection;
  draft?: DraftPreview;
}) {
  const saved = configurationPreview(channel.definition, selection);
  const scope = {
    channel: 'Channel settings',
    consumer: 'Agent',
    producer: 'Source',
    toolsets: 'Channel settings',
  }[selection.kind];
  return (
    <>
      {saved && (
        <JsonCard
          title="Saved JSON"
          context={`${scope} · Version ${channel.version}`}
          value={saved}
        />
      )}
      {draft?.map(({ kind, credentialChanges, result }) => {
        const title = kind === 'channel' ? 'Draft JSON' : 'Draft routing JSON';
        if (!result.valid)
          return (
            <section className="studio-drawer__json" key={kind} aria-label={title}>
              <h3>{title}</h3>
              <p>Resolve these draft issues to preview the configuration.</p>
              {credentialChanges && <p>Credential changes are pending. Values are hidden.</p>}
              <ul>
                {result.issues.map((issue, index) => (
                  <li key={index}>{issue.message}</li>
                ))}
              </ul>
            </section>
          );
        const value =
          kind === 'routing'
            ? routingPreview(result.body.routing, selection)
            : configurationPreview(result.body, selection);
        return (
          <JsonCard
            key={kind}
            title={title}
            context={`${scope} · From version ${channel.version}`}
            value={credentialChanges ? { ...value, credentials: '[redacted]' } : value}
          />
        );
      })}
    </>
  );
}
