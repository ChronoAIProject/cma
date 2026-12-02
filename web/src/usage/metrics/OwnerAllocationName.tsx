import { Tooltip } from '../../ui/Tooltip';

export function ownerAllocationText(row: { label: string; disambiguator?: string }) {
  return row.disambiguator ? `${row.label} · ${row.disambiguator}` : row.label;
}

/** Keep full identity text outside the virtual scroll viewport's clipping box. */
export function OwnerAllocationName({
  label,
  disambiguator,
}: {
  readonly label: string;
  readonly disambiguator?: string;
}) {
  const text = ownerAllocationText({ label, disambiguator });
  return (
    <Tooltip
      className="usage-owner-allocation__full"
      hoverable
      trigger={
        <span
          className="usage-owner-allocation__name"
          tabIndex={0}
          role="img"
          aria-label={text}
          title={text}
        >
          <span>{label}</span>
          {disambiguator && <small>{disambiguator}</small>}
        </span>
      }
    >
      {text}
    </Tooltip>
  );
}
