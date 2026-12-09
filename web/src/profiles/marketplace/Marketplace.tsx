import { focusWhenUnclaimed } from '../../ui/focusWhenUnclaimed';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { useProfilePages } from '../../data/profiles/queries';
import { Presence } from '../../ui/Presence';
import { useEffect, useRef, useState } from 'react';
import type { AppRoute, ProfileKind } from '../../routing/routes';
import { Button } from '../../ui/Button';
import { Input } from '../../ui/Input';
import { IconSearchOutline16 } from '../../ui/icons';
import { ProfileTabs } from '../ProfileTabs';
import { ProfileCard } from '../ProfileCard';
import type { MarketplaceClient } from './client';
import '../Profiles.css';
import './Marketplace.css';

export function Marketplace({
  client,
  onNavigate,
  initialKind = 'sandbox',
}: {
  readonly client: Pick<MarketplaceClient, 'listMarketplace'>;
  readonly onNavigate: (route: AppRoute) => void;
  readonly initialKind?: ProfileKind;
}) {
  const [kind, setKind] = useState(initialKind);
  const [query, setQuery] = useState('');
  const [search, setSearch] = useState(query);
  useEffect(() => {
    const timer = setTimeout(() => setSearch(query), 200);
    return () => clearTimeout(timer);
  }, [query]);
  const { items, error, loading, hasMore, more, reload } = useProfilePages(
    client,
    ['marketplace', kind, search],
    (cursor, signal) => client.listMarketplace(kind, search, { cursor, signal }),
  );
  const searching = query !== search;
  const visibleItems = searching ? [] : items;
  const busy = searching || loading;
  const readError = searching ? undefined : error;
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    document.title = 'Marketplace · CMA';
    focusWhenUnclaimed(heading.current);
    return () => {
      document.title = 'CMA';
    };
  }, []);
  return (
    <section className="marketplace">
      <header className="profiles-home__header">
        <h1 ref={heading} tabIndex={-1}>
          Marketplace
        </h1>
      </header>
      <div className="profile-field">
        <label className="sr-only" htmlFor="marketplace-search">
          Search marketplace
        </label>
        <Input
          id="marketplace-search"
          value={query}
          icon={<IconSearchOutline16 />}
          placeholder="Search profiles"
          aria-describedby="marketplace-search-help"
          onChange={(event) => setQuery(event.target.value)}
        />
        <p id="marketplace-search-help" className="profile-field__help">
          Search the names and descriptions of public profiles.
        </p>
      </div>
      <ProfileTabs kind={kind} onChange={setKind} loading={busy}>
        <ul className="profile-card-grid">
          {visibleItems.map((entry) => {
            const route: AppRoute = {
              kind: 'marketplace_profile',
              profileKind: entry.kind,
              profileId: entry.id,
            };
            return (
              <li key={entry.id}>
                <ProfileCard
                  name={entry.name}
                  description={entry.description}
                  route={route}
                  onNavigate={onNavigate}
                  visibility="public"
                  revision={entry.latestRevision}
                  author={entry.ownerDisplay}
                  usesCount={entry.usesCount}
                  timestamp={entry.publishedAt}
                  timestampLabel="Published"
                />
              </li>
            );
          })}
        </ul>
        {busy ? <AsyncStatus kind="loading" message="Loading profiles" /> : null}
        <>
          {readError === undefined ? (
            !busy && visibleItems.length === 0 ? (
              <p>No matching profiles</p>
            ) : null
          ) : null}
          <Presence>
            {readError === undefined ? null : (
              <div role="alert">
                <p>
                  {typeof readError === 'object' &&
                  'code' in readError &&
                  readError.code === 'marketplace_disabled'
                    ? 'The marketplace is currently unavailable.'
                    : 'Marketplace profiles could not be loaded.'}
                </p>
                <Button onClick={reload}>Try again</Button>
              </div>
            )}
          </Presence>
        </>
        {!hasMore ? null : (
          <Button disabled={busy} onClick={more}>
            More profiles
          </Button>
        )}
      </ProfileTabs>
    </section>
  );
}
