import { AsyncStatus } from './AsyncStatus';
import lockupLight from '../assets/brand/pixel/lockup-light.svg?inline';
import lockupDark from '../assets/brand/pixel/lockup-dark.svg?inline';
import './Skeleton.css';

/**
 * A placeholder in the shape of what is loading — the shared style contracts
 *
 * A bare "Loading…" sentence or a full-screen character leaves the layout to
 * jump when the content arrives; a skeleton reserves its geometry. Decorative
 * only: the owner keeps one polite status saying what is loading.
 */
export function Skeleton({
  width = '100%',
  height = 12,
  radius = 6,
}: {
  readonly width?: number | string;
  readonly height?: number;
  readonly radius?: number;
}) {
  return (
    <span
      className="skeleton skeleton-block"
      aria-hidden="true"
      style={{ width, height, borderRadius: radius }}
    />
  );
}

/** Rows of a list while it loads: a short line over a shorter one, repeated. */
export function SkeletonRows({
  rows = 3,
  label,
}: {
  readonly rows?: number;
  readonly label: string;
}) {
  return (
    <AsyncStatus className="skeleton-rows" live="polite" aria-label={label}>
      {Array.from({ length: rows }, (_, index) => (
        <div className="skeleton-rows__row" key={index}>
          <Skeleton width={`${String(72 - ((index * 13) % 30))}%`} height={12} />
          <Skeleton width={`${String(40 - ((index * 7) % 15))}%`} height={10} />
        </div>
      ))}
    </AsyncStatus>
  );
}

/**
 * The console's outline while identity is checked: a sidebar and a page in
 * skeleton, so the frame is already where it will be when the console paints.
 */
export function ShellLoading({
  label,
  branded = false,
}: {
  readonly label: string;
  readonly branded?: boolean;
}) {
  return (
    <AsyncStatus
      className={branded ? 'shell-loading shell-loading--branded' : 'shell-loading'}
      live="polite"
      aria-label={label}
    >
      <div className="shell-loading__rail" aria-hidden="true">
        {branded ? (
          <div className="shell-loading__brand">
            <img src={lockupLight} width={128} height={40} alt="" data-light />
            <img src={lockupDark} width={128} height={40} alt="" data-dark />
          </div>
        ) : (
          <span className="skeleton skeleton-block" />
        )}
        <span className="skeleton skeleton-block" />
        <span className="skeleton skeleton-block" />
        <span className="skeleton skeleton-block" />
        <span className="skeleton skeleton-block" />
      </div>
      <div className="shell-loading__page" aria-hidden="true">
        <span className="skeleton skeleton-block" />
        <span className="skeleton skeleton-block" />
        <span className="skeleton skeleton-block" />
        <span className="skeleton skeleton-block" />
      </div>
    </AsyncStatus>
  );
}
