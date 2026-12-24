import { useContext } from 'react';
import type { Capability } from '../auth/types';
import { QueryIdentity } from '../data/queryIdentity';
import { useUsageFilterOptions } from '../data/usage/members';
import { userOption } from '../usage/metrics/FilterOptionPickerUser';
import { OwnerOperations } from './OwnerOperations';
import type { OperatorClient } from '../api/operator';
import styles from './OwnerPanel.module.css';

export function OwnerPanel({
  owner,
  capabilities,
  client,
}: {
  owner: string;
  capabilities: readonly Capability[];
  client: OperatorClient;
}) {
  const authority = useContext(QueryIdentity);
  const enabled =
    authority.ready &&
    !!owner.trim() &&
    capabilities.includes('read_all_sandboxes') &&
    (capabilities.includes('configure_platform') || capabilities.includes('read_activity_log'));
  const lookup = useUsageFilterOptions(
    client.adminUsageMetrics,
    'owner',
    undefined,
    { selected: owner },
    enabled,
  );
  if (!enabled) return null;
  const match = lookup.data?.items.find((item) => item.value === owner);
  const name = match && userOption(match)?.label;
  if (!name) return lookup.loading ? null : <p>User unavailable. Select another user.</p>;
  return (
    <section className={styles.owner} aria-label="User details">
      <h2 className={styles.name}>{name}</h2>
      <OwnerOperations
        owner={owner}
        ownerLabel={name}
        client={client}
        capabilities={capabilities}
      />
    </section>
  );
}
