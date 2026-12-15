import { focusElement } from '../ui/focus/focusElement';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Picker } from '../ui/Picker';
import { Presence } from '../ui/Presence';
import { useEffect, useRef, useState } from 'react';
import type { TriggerDocument } from '@cma/client';
import { usePublisherRead } from '../data/publisherReads';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { IconEditOutline16, IconPlusOutline16, IconRefreshOutline16 } from '../ui/icons';
import type { TriggerPublisherClient } from './client';
import { BadgePreview } from './BadgePreview';
import { SnippetTabs } from './SnippetTabs';

export function EmbedPanel({
  client,
  document,
  onManageSources,
  onEdit,
}: {
  readonly client: TriggerPublisherClient;
  readonly document: TriggerDocument;
  readonly onManageSources: () => void;
  readonly onEdit?: () => void;
}) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    focusElement(heading.current);
  }, []);
  const placements = document.placements.filter((placement) => placement.retired_at === undefined);
  const [placementId, setPlacementId] = useState(placements[0]?.id ?? '');
  const selectedId = placements.some((placement) => placement.id === placementId)
    ? placementId
    : (placements[0]?.id ?? '');
  const [reload, setReload] = useState(0);
  const { id, revision_count: revision, availability } = document;
  const embed = usePublisherRead(
    client,
    ['embed', id, revision, availability, selectedId, reload],
    selectedId !== '' && availability === 'published'
      ? (signal) => client.triggers.embed(id, selectedId, { signal })
      : undefined,
  );
  const { data: stats, failed: statsFailure } = usePublisherRead(
    client,
    ['stats', id, reload],
    (signal) => client.triggers.stats(id, { signal }),
  );
  const { data: descriptor } = embed;
  const failure = embed.failed ? 'The embed descriptor could not be loaded.' : undefined;
  const selectedStats = stats?.placements.find(
    (placement) => placement.placement_id === selectedId,
  );
  return (
    <section className="trigger-embed" aria-labelledby="trigger-embed-title">
      <div className="trigger-section-heading">
        <h2 id="trigger-embed-title" ref={heading} tabIndex={-1}>
          Embed revision {document.revision_count}
        </h2>
        <div className="trigger-section-heading__actions">
          <Button
            variant="outline"
            size="sm"
            icon={<IconEditOutline16 />}
            onClick={onManageSources}
          >
            Source URLs
          </Button>
          {onEdit ? (
            <Button variant="outline" size="sm" icon={<IconEditOutline16 />} onClick={onEdit}>
              Edit Trigger
            </Button>
          ) : null}
        </div>
      </div>
      {document.availability !== 'published' ? (
        <p>This Trigger is not available for new launches.</p>
      ) : placements.length === 0 ? (
        <div className="trigger-empty-sources">
          <p>
            Add the HTTPS URL of the page where this button will appear to generate its embed code.
          </p>
          <div className="trigger-inline-actions">
            <Button
              variant="outline"
              size="sm"
              icon={<IconPlusOutline16 />}
              onClick={onManageSources}
            >
              Add source URL
            </Button>
          </div>
        </div>
      ) : (
        <>
          <div className="trigger-field">
            <label htmlFor="embed-placement">Placement</label>
            <Picker
              id="embed-placement"
              value={selectedId}
              onChange={(choice) => setPlacementId(choice)}
              label="Placement"
              options={placements.map((placement) => ({
                value: placement.id,
                label: placement.label || placement.source_url,
              }))}
            />
          </div>
          <>
            {failure === undefined ? (
              descriptor === undefined ? (
                <AsyncStatus as="p" live="polite">
                  Loading embed
                </AsyncStatus>
              ) : (
                <>
                  <BadgePreview url={descriptor.badge_url} label={descriptor.label_text} />
                  <SnippetTabs descriptor={descriptor} />
                </>
              )
            ) : null}
            <Presence>
              {failure === undefined ? null : (
                <Alert
                  tone="error"
                  actions={
                    <Button
                      variant="outline"
                      size="sm"
                      icon={<IconRefreshOutline16 />}
                      onClick={() => setReload((value) => value + 1)}
                    >
                      Try again
                    </Button>
                  }
                >
                  {failure}
                </Alert>
              )}
            </Presence>
          </>
        </>
      )}
      <dl className="trigger-stats" aria-label="Trigger statistics">
        <div>
          <dt>Launches, all placements</dt>
          <dd>{stats?.totals.launches_total ?? (statsFailure ? 'Unavailable' : 'Loading')}</dd>
        </div>
        <div>
          <dt>Launches, selected placement</dt>
          <dd>
            {selectedId === ''
              ? 'No placement'
              : stats === undefined
                ? statsFailure
                  ? 'Unavailable'
                  : 'Loading'
                : (selectedStats?.launches_total ?? 'Unavailable')}
          </dd>
        </div>
        <div>
          <dt>Agents ready</dt>
          <dd>{stats?.totals.agents_ready_total ?? (statsFailure ? 'Unavailable' : 'Loading')}</dd>
        </div>
      </dl>
      {statsFailure ? (
        <div className="trigger-inline-actions">
          <Button
            variant="outline"
            size="sm"
            icon={<IconRefreshOutline16 />}
            onClick={() => setReload((value) => value + 1)}
          >
            Retry statistics
          </Button>
        </div>
      ) : null}
    </section>
  );
}
