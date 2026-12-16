import { useState, type ReactNode } from 'react';
import { createTable, flexRender, getCoreRowModel, type ColumnDef } from '@tanstack/react-table';
import type { UsageMetricRow, UsageMetricSort } from '@cma/client';
import { Badge } from '../../ui/Badge';
import { Button } from '../../ui/Button';
import { IconCloseOutline16, IconEllipsisOutline16 } from '../../ui/icons';
import { Table, TableCell, type TableColumn } from '../../ui/Table';
import { Popover } from '../../ui/Popover';
import { UsageIdentity } from './UsageIdentity';
import { formatUsageDateTime } from './UsageOverviewHeader';
import { usageRowStatusPresentation } from './lifecyclePresentation';
import { sandboxRowDisambiguators, sandboxRowIdentity } from './sandboxRowIdentity';
import styles from './OpsSandboxTable.module.css';

interface OpsTableProps {
  headerClipped: boolean;
  items?: readonly UsageMetricRow[];
  firstPageRows?: number;
  loading: boolean;
  stale: boolean;
  disabled: boolean;
  sort: UsageMetricSort;
  order: 'asc' | 'desc';
  onSort: (sort: UsageMetricSort) => void;
  selectOwner?: (owner: string) => void;
  onDetail: (row: UsageMetricRow, trigger: HTMLElement) => void;
  actions?: (
    row: UsageMetricRow,
    identity: string,
    disabled: boolean,
    close?: () => void,
  ) => ReactNode;
}

type InventoryItem = UsageMetricRow &
  Pick<OpsTableProps, 'disabled' | 'selectOwner' | 'stale' | 'onDetail' | 'actions'> & {
    identity: string;
  };

const columns: ColumnDef<InventoryItem>[] = [
  {
    accessorKey: 'name',
    header: 'Sandbox',
    cell: ({ row: { original } }) => {
      const { disabled, onDetail } = original;
      return (
        <Button
          size="sm"
          placement={styles.link}
          title={original.identity}
          data-usage-sandbox-trigger={original.sandbox_id}
          aria-disabled={disabled || undefined}
          tabIndex={disabled ? -1 : undefined}
          onClick={disabled ? undefined : (event) => onDetail(original, event.currentTarget)}
        >
          {original.identity}
        </Button>
      );
    },
  },
  {
    accessorKey: 'owner',
    header: 'Owner',
    cell: ({ row: { original } }) => {
      const name = original.owner.display_name?.trim();
      const { disabled, selectOwner } = original;
      if (!selectOwner || !name || name === original.owner.subject) return 'Name unavailable';
      return (
        <Button
          size="sm"
          placement={styles.link}
          title={name}
          aria-label={name + ' · Owner of ' + original.identity}
          aria-disabled={disabled || undefined}
          tabIndex={disabled ? -1 : undefined}
          onClick={disabled ? undefined : () => selectOwner(original.owner.subject)}
        >
          <span>{name}</span>
        </Button>
      );
    },
  },
  {
    accessorKey: 'status',
    header: 'Status',
    cell: ({ row }) => {
      const status = usageRowStatusPresentation(row.original, { reportStale: row.original.stale });
      return (
        <Badge tone={status.tone} wrap>
          {status.label}
        </Badge>
      );
    },
  },
  {
    accessorKey: 'agent_count',
    header: 'Agents',
    enableSorting: false,
    cell: ({ row }) => (
      <span>
        {row.original.agent_count}
        <span className={styles.mobile}>
          {' '}
          {row.original.agent_count === 1 ? 'Agent' : 'Agents'}
        </span>
      </span>
    ),
  },
  {
    accessorKey: 'last_activity_at',
    header: 'Last activity (SGT)',
    cell: ({ row }) => {
      const time = row.original.last_activity_at;
      return time == null ? 'Not observed' : formatUsageDateTime(time);
    },
  },
  {
    id: 'details',
    header: 'Details',
    enableSorting: false,
    cell: ({ row }) => <SandboxInfo item={row.original} />,
  },
];
const personalColumns = columns.filter(
  (column) => !('accessorKey' in column && column.accessorKey === 'owner'),
);

export function OpsSandboxTable({
  items,
  firstPageRows,
  headerClipped,
  loading,
  stale,
  disabled,
  sort,
  order,
  onSort,
  selectOwner,
  onDetail,
  actions,
}: OpsTableProps) {
  const suffixes = sandboxRowDisambiguators(items ?? []);
  const data = (items ?? []).map((item) => ({
    ...item,
    disabled,
    stale,
    actions,
    selectOwner,
    onDetail,
    identity: sandboxRowIdentity(item, suffixes.get(item.sandbox_id)),
  }));
  // The report API orders the full result and issues opaque cursors. Never sort just this page.
  const table = createTable<InventoryItem>({
    data,
    columns: selectOwner ? columns : personalColumns,
    getCoreRowModel: getCoreRowModel(),
    getRowId: (row) => row.sandbox_id,
    state: {
      sorting: [{ id: sort, desc: order === 'desc' }],
      columnPinning: {},
      columnOrder: [],
      columnVisibility: {},
    },
    onStateChange: () => {},
    renderFallbackValue: null,
    manualPagination: true,
    manualSorting: true,
    enableMultiSort: false,
    enableSortingRemoval: false,
    sortDescFirst: false,
    onSortingChange: (update) => {
      const next = typeof update === 'function' ? update(table.getState().sorting) : update;
      if (next[0]) onSort(next[0].id as UsageMetricSort);
    },
  });
  const headers = table.getFlatHeaders().map(({ column }): TableColumn => {
    const sorted = column.getIsSorted();
    return {
      header: String(column.columnDef.header),
      sort: sorted ? (sorted === 'desc' ? 'descending' : 'ascending') : undefined,
      onSort: !headerClipped && column.getCanSort() ? () => column.toggleSorting() : undefined,
    };
  });
  return (
    <Table
      label="Sandbox inventory"
      placement={
        selectOwner
          ? styles.inventory
          : `${styles.inventory} ${styles.personal} ${firstPageRows ? styles.compactPlaceholders : ''}`
      }
      placeholderRows={firstPageRows === 0 ? 1 : firstPageRows}
      columns={headers}
      loading={loading}
      loadingLabel={items ? 'Refreshing records' : 'Loading usage page'}
      empty={items ? 'No Sandboxes match this selection.' : undefined}
    >
      {table.getRowModel().rows.map((row) => (
        <tr key={row.id} className={styles.row}>
          {row.getVisibleCells().map((cell) => (
            <TableCell key={cell.id}>
              {flexRender(cell.column.columnDef.cell, cell.getContext())}
            </TableCell>
          ))}
        </tr>
      ))}
    </Table>
  );
}

function SandboxInfo({ item }: { item: InventoryItem }) {
  const [open, setOpen] = useState(false);
  const close = () => setOpen(false);
  const name = item.identity;
  const status = usageRowStatusPresentation(item, { reportStale: item.stale });
  const fields = [
    ['Sandbox ID', item.sandbox_id],
    ...(item.selectOwner ? [['Owner ID', item.owner.subject] as const] : []),
    ['Runtime image', item.runtime_version],
  ] as const;
  return (
    <Popover
      open={open}
      onClose={close}
      label={'Sandbox details for ' + name}
      side="bottom"
      align="end"
      cardClassName={styles.details}
      anchor={(props) => (
        <Button
          {...props}
          icon={<IconEllipsisOutline16 />}
          size="sm"
          title="Sandbox details and actions"
          aria-label={'Details for ' + name}
          onClick={() => setOpen(!open)}
        />
      )}
    >
      <div className={styles.detailTitle}>
        <strong>{name}</strong>
        <Button
          size="sm"
          icon={<IconCloseOutline16 />}
          aria-label="Close sandbox details"
          title="Close"
          onClick={close}
        />
      </div>
      <div className={styles.detailMeta}>
        <Badge tone={status.tone} wrap>
          {status.label}
        </Badge>
        {item.selectOwner && <span>{item.owner.display_name || 'Name unavailable'}</span>}
        <span>
          {item.agent_count} {item.agent_count === 1 ? 'Agent' : 'Agents'}
        </span>
      </div>
      <dl className={styles.identifiers}>
        {fields.map(([label, value]) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd>
              {value ? (
                <UsageIdentity
                  label={label === 'Runtime image' ? 'runtime image' : label}
                  value={value}
                  context={name}
                />
              ) : (
                'Not bound'
              )}
            </dd>
          </div>
        ))}
      </dl>
      {item.actions && (
        <div className={styles.actions}>{item.actions(item, name, item.stale, close)}</div>
      )}
    </Popover>
  );
}
