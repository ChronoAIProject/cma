import { focusWhenUnclaimed } from '../ui/focusWhenUnclaimed';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useProfilePages } from '../data/profiles/queries';
import { Presence } from '../ui/Presence';
import { useEffect, useRef, useState } from 'react';
import type { AppRoute, ProfileKind } from '../routing/routes';
import { Button } from '../ui/Button';
import { IconPlusOutline16 } from '../ui/icons';
import type { ProfilesClient } from './client';
import { PROFILE_KINDS, ProfileTabs } from './ProfileTabs';
import { ProfileCard } from './ProfileCard';
import './Profiles.css';

export function ProfilesHome({
  client,
  onNavigate,
  onNewProfile,
  initialKind = 'sandbox',
  canManage = true,
}: {
  readonly client: ProfilesClient;
  readonly onNavigate: (route: AppRoute) => void;
  readonly onNewProfile: (kind: ProfileKind) => void;
  readonly initialKind?: ProfileKind;
  readonly canManage?: boolean;
}) {
  const [kind, setKind] = useState(initialKind);
  const { items, error, loading, hasMore, more, reload } = useProfilePages(
    client,
    ['owned', kind],
    (cursor, signal) => client.listProfiles(kind, { cursor, signal }),
  );
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    document.title = 'Profiles · CMA';
    focusWhenUnclaimed(heading.current);
    return () => {
      document.title = 'CMA';
    };
  }, []);
  const label = PROFILE_KINDS.find((entry) => entry.kind === kind)?.label ?? 'Agent';
  return (
    <section className="profiles-home">
      <header className="profiles-home__header">
        <h1 ref={heading} tabIndex={-1}>
          Profiles
        </h1>
        {canManage ? (
          <Button icon={<IconPlusOutline16 />} variant="primary" onClick={() => onNewProfile(kind)}>
            New profile
          </Button>
        ) : null}
      </header>
      <ProfileTabs kind={kind} onChange={setKind} loading={loading}>
        <ul className="profile-card-grid">
          {items.map((profile) => {
            const route: AppRoute = { kind: 'profile', profileKind: kind, profileId: profile.id };
            return (
              <li key={profile.id}>
                <ProfileCard
                  name={profile.name}
                  description={profile.description}
                  route={route}
                  onNavigate={onNavigate}
                  visibility={profile.visibility}
                  revision={profile.latestRevision?.revision}
                  retired={profile.retiredAt !== undefined}
                  usesCount={profile.usesCount}
                  timestamp={profile.updatedAt}
                  timestampLabel="Updated"
                />
              </li>
            );
          })}
        </ul>
        {loading ? <AsyncStatus kind="loading" message="Loading profiles" /> : null}
        <>
          {error === undefined ? (
            !loading && items.length === 0 ? (
              <p>No {label.toLowerCase()} profiles yet.</p>
            ) : null
          ) : null}
          <Presence>
            {error === undefined ? null : (
              <div role="alert">
                <p>Profiles could not be loaded.</p>
                <Button onClick={reload}>Try again</Button>
              </div>
            )}
          </Presence>
        </>
        {!hasMore ? null : (
          <Button disabled={loading} onClick={more}>
            More profiles
          </Button>
        )}
      </ProfileTabs>
    </section>
  );
}
