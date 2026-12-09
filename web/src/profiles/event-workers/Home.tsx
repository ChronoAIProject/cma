import { useEffect } from 'react';
import type { EventWorkerProfiles } from '@cma/client';
import type { AppRoute } from '../../routing/routes';
import { routePath } from '../../routing/routes';
import { useProfilePages } from '../../data/profileReads';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { Button } from '../../ui/Button';
import '../ProfileCard.css';
import { problem } from '../../bots/model';

export function EventWorkersHome({
  client,
  onNavigate,
  canManage,
}: {
  readonly client: Pick<EventWorkerProfiles, 'list'>;
  readonly onNavigate: (route: AppRoute) => void;
  readonly canManage: boolean;
}) {
  const {
    items: rows,
    loading,
    error,
    next,
    more,
    retry,
  } = useProfilePages(
    undefined,
    client,
    ['event-workers'],
    async (after, signal) => {
      const page = await client.list({ after, signal });
      return { items: page.items, next: page.next_after ?? undefined };
    },
    canManage,
  );
  useEffect(() => {
    document.title = 'Event Worker Profiles · CMA';
    return () => {
      document.title = 'CMA';
    };
  }, []);
  return (
    <section className="profiles-home">
      <header className="profiles-home__header">
        <h1>Event Worker Profiles</h1>
        {canManage ? (
          <Button
            variant="primary"
            onClick={() => onNavigate({ kind: 'event_worker_profile', profileId: 'new' })}
          >
            New worker profile
          </Button>
        ) : null}
      </header>
      <p>
        A complete, versioned configuration for a Bot’s model, permissions, context and environment.
      </p>
      {!canManage ? (
        <p>You do not have permission to manage profiles.</p>
      ) : (
        <>
          <ul className="profile-card-grid">
            {rows.map((row) => {
              const route: AppRoute = { kind: 'event_worker_profile', profileId: row.id };
              return (
                <li key={row.id}>
                  <article className="profile-card">
                    <div className="profile-card__kind">Event worker</div>
                    <h2>
                      <a
                        href={routePath(route)}
                        onClick={(event) => {
                          if (
                            event.button === 0 &&
                            !event.metaKey &&
                            !event.ctrlKey &&
                            !event.shiftKey &&
                            !event.altKey
                          ) {
                            event.preventDefault();
                            onNavigate(route);
                          }
                        }}
                      >
                        {row.source.name}
                      </a>
                    </h2>
                    <div className="profile-card__badges">Revision {row.revision}</div>
                    <p className="profile-card__description">{row.source.description}</p>
                    <footer className="profile-card__footer">
                      <span>{row.profile.model.model}</span>
                      <time dateTime={row.updated_at}>
                        Updated {new Date(row.updated_at).toLocaleDateString()}
                      </time>
                    </footer>
                  </article>
                </li>
              );
            })}
          </ul>
          {loading ? <AsyncStatus kind="loading" message="Loading worker profiles" /> : null}
          {error === null ? (
            !loading && rows.length === 0 ? (
              <p>No Event Worker Profiles yet. Create one from your published CMA profiles.</p>
            ) : null
          ) : (
            <div role="alert">
              <p>{problem(error)}</p>
              <Button onClick={retry}>Try again</Button>
            </div>
          )}
          {!next ? null : (
            <Button disabled={loading} onClick={more}>
              More worker profiles
            </Button>
          )}
        </>
      )}
    </section>
  );
}
