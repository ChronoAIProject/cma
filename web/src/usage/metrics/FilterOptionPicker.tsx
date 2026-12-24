import { AsyncStatus } from '../../ui/AsyncStatus';
import { useEffect, useState } from 'react';
import type { UsageFilterOptionsQuery } from '@cma/client';
import { Button } from '../../ui/Button';
import { Menu } from '../../ui/Menu';
import { IconChevronDownOutline14 } from '../../ui/icons';
import { useUsageFilterOptions } from '../../data/usage/members';
import { userOption } from './FilterOptionPickerUser';
import { MetricsNotice } from './MetricsNotice';
import type { MetricsClient } from '../../data/usage/model';

/** One bounded page at a time, independent of every report/polling lifecycle. */
export function FilterOptionPicker({
  api,
  kind,
  owner,
  value,
  onChange,
  active,
}: {
  readonly api: MetricsClient;
  readonly kind: UsageFilterOptionsQuery['kind'];
  readonly owner?: string;
  readonly value: string;
  readonly onChange: (value: string) => void;
  readonly active: boolean;
}) {
  const label = kind === 'owner' ? 'User' : kind === 'sandbox' ? 'Sandbox' : 'Runtime version';
  const all = kind === 'owner' ? 'Everyone' : kind === 'sandbox' ? 'All Sandboxes' : 'Any runtime';
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState('');
  const [query, setQuery] = useState({
    search: '',
    cursors: [undefined] as (string | undefined)[],
  });
  const [chosen, setChosen] = useState<{ value: string; label: string }>();
  const close = () => {
    setOpen(false);
    setSearch('');
    setQuery({ search: '', cursors: [undefined] });
  };
  useEffect(() => {
    if (search === query.search) return;
    const timer = setTimeout(() => setQuery({ search, cursors: [undefined] }), 250);
    return () => clearTimeout(timer);
  }, [search, query.search]);
  const cursor = query.cursors.at(-1);
  const page = useUsageFilterOptions(
    api,
    kind,
    owner,
    { search: query.search.trim(), cursor },
    active && open && search === query.search,
  );
  const selected = useUsageFilterOptions(
    api,
    kind,
    owner,
    { selected: value },
    active && !!value && (kind === 'owner' || chosen?.value !== value),
  );
  const match = selected.data?.items.find((item) => item.value === value);
  const current =
    chosen?.value === value && (kind !== 'owner' || selected.loading)
      ? chosen
      : match && kind === 'owner'
        ? userOption(match)
        : match;
  const currentLabel = !value
    ? all
    : (current?.label ??
      (selected.loading ? `Loading ${label.toLowerCase()}…` : `${label} unavailable`));
  const waiting = search !== query.search || page.loading;
  const failure = page.error ?? (value && !current ? selected.error : undefined);
  const items = waiting || page.error ? [] : (page.data?.items ?? []);
  const options = kind === 'owner' ? items.flatMap((item) => userOption(item) ?? []) : items;
  const retry = () => {
    page.retry();
    selected.retry();
  };
  return (
    <div className="usage-metric-selector">
      <span className="usage-filter-label">{label}</span>
      <Menu
        open={open && active}
        label={`${label} choices`}
        placement="usage-filter-control"
        matchAnchorWidth
        selectedId={value}
        search={{
          label: `Search ${label.toLowerCase()} choices`,
          value: search,
          onChange: setSearch,
        }}
        items={[
          { id: '', label: all },
          ...options.map((option) => ({
            id: option.value,
            label: option.label,
            reason:
              options.filter((other) => other.label === option.label).length > 1
                ? option.disambiguator
                : undefined,
          })),
        ]}
        onSelect={(next) => {
          setChosen(options.find((option) => option.value === next));
          onChange(next);
          close();
        }}
        onClose={close}
        anchor={
          <Button
            variant="outline"
            placement="usage-discovery-control"
            aria-label={`${label}: ${currentLabel}`}
            title={currentLabel}
            aria-haspopup="menu"
            aria-expanded={open && active}
            onClick={() => (open ? close() : setOpen(true))}
          >
            <span className="usage-discovery-value">{currentLabel}</span>
            <IconChevronDownOutline14 />
          </Button>
        }
        footer={
          <div className="usage-option-footer">
            {waiting && (
              <AsyncStatus as="p" live="polite">
                Loading {label.toLowerCase()} choices…
              </AsyncStatus>
            )}
            <MetricsNotice
              failure={failure || undefined}
              onRetry={retry}
              retryLabel="Retry choices"
            />
            {!waiting && !failure && options.length === 0 && (
              <AsyncStatus as="p" live="polite">
                No matching {label.toLowerCase()} choices.
              </AsyncStatus>
            )}
            {value && !current && !selected.loading && !selected.error && (
              <AsyncStatus as="p" live="polite">
                The selected {label.toLowerCase()} is no longer available. Clear it or choose
                another.
              </AsyncStatus>
            )}
            <div className="usage-option-pages">
              <Button
                variant="outline"
                size="sm"
                disabled={waiting || query.cursors.length === 1}
                onClick={() =>
                  setQuery((previous) => ({ ...previous, cursors: previous.cursors.slice(0, -1) }))
                }
              >
                Previous choices
              </Button>
              <Button
                variant="outline"
                size="sm"
                disabled={waiting || !!page.error || !page.data?.next}
                onClick={() => {
                  const next = page.data?.next;
                  if (next && !query.cursors.includes(next))
                    setQuery((previous) => ({ ...previous, cursors: [...previous.cursors, next] }));
                }}
              >
                Next choices
              </Button>
            </div>
          </div>
        }
      />
    </div>
  );
}
