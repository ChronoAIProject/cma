import type { StoredPlatformSettings } from '@cma/client';

type Limits = NonNullable<StoredPlatformSettings['runtime_capacity']>;

export function RuntimeCapacity({ capacity }: { readonly capacity: Limits }) {
  const rows = [
    ['Conversation and desktop streams', capacity.streams],
    ['Runtime requests', capacity.requests],
    ['Runtime connections', capacity.connections],
  ] as const;
  const separate = capacity.unpooled_requests;
  return (
    <section className="operator-setting-card" aria-label="Runtime capacity">
      <h3>Runtime capacity</h3>
      <p className="operator-notice">
        Limits on this Agent Manager. Reserved slots protect control and recovery operations.
      </p>
      <dl className="operator-setting-values">
        {rows.map(([label, slots]) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd>
              {slots.ordinary} ordinary, {slots.reserved} reserved
            </dd>
          </div>
        ))}
      </dl>
      {separate && (
        <p className="operator-notice">
          Requests outside the connection pool share the request limit, with {separate.ordinary}{' '}
          ordinary and {separate.reserved} reserved slots.
        </p>
      )}
    </section>
  );
}
