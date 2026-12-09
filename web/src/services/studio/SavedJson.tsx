import { useState } from 'react';
import { Button } from '../../ui/Button';
import type { Channel } from '../channelTypes';
import { consumerConfig, list, object, text, type ChannelSelection } from '../channelTopology';

function sourcePreview(value: unknown) {
  const source = object(value);
  return {
    type: text(source.type, '') || undefined,
    platform: text(source.platform, '') || undefined,
    authentication: text(object(source.auth).type, '') || undefined,
    admission: text(object(source.admission).type, '') || undefined,
    route_count: list(source.route_ids).length,
  };
}

function consumerPreview(value: unknown) {
  const consumer = object(value);
  const provider = object(consumer.provider);
  const target = object(provider.target);
  return {
    provider: text(provider.slug, '') || undefined,
    target: { type: text(target.type, '') || undefined },
    reply: { auto_final: object(consumer.reply).auto_final === true },
  };
}

export function SavedJson({
  channel,
  selection,
}: {
  channel: Channel;
  selection: ChannelSelection;
}) {
  const [status, setStatus] = useState('');
  const definition = channel.definition;
  // Project the known public fields so opaque configuration cannot enter the preview.
  const config =
    selection.kind === 'producer'
      ? sourcePreview(definition.sources[selection.index])
      : selection.kind === 'consumer'
        ? consumerPreview(consumerConfig(channel, selection.id))
        : {
            name: definition.name,
            sources: definition.sources.map(sourcePreview),
            grouping: text(object(definition.partition).key, '') || undefined,
            ...consumerPreview(definition),
          };
  const preview = JSON.stringify(config, null, 2);

  async function copy() {
    try {
      await navigator.clipboard.writeText(preview);
      setStatus('Redacted JSON copied.');
    } catch {
      setStatus('Could not copy. Select the JSON to copy it manually.');
    }
  }

  return (
    <section className="studio-drawer__json" aria-label="Saved JSON">
      <h3>Saved JSON</h3>
      <p>Version {channel.version} · Read-only · Credentials and private fields omitted</p>
      <pre>{preview}</pre>
      <Button onClick={() => void copy()}>Copy redacted JSON</Button>
      {status && <p role="status">{status}</p>}
    </section>
  );
}
