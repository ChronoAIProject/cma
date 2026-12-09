import type { TriggerButtonLabel, TriggerTheme } from '@cma/client';
import { pixelBrand } from '../assets/brand/pixel/identity';
import { useBrandTheme } from '../brand/AgentMascot';
import { Badge } from '../ui/Badge';
import { LABELS } from './model';

// Match the public badge's text lengths so the preview retains its proportions.
const textLengths: Record<TriggerButtonLabel, number> = {
  open_in_cma: 78,
  chat_with_this: 84,
  run_with_cma: 82,
  try_it: 31,
};

export function DraftBadge({
  label,
  theme,
}: {
  readonly label: TriggerButtonLabel;
  readonly theme: TriggerTheme;
}) {
  const appearance = useBrandTheme();
  const previewTheme = theme === 'auto' ? appearance : theme;
  const textLength = textLengths[label];
  const width = textLength + 48;
  return (
    <span className="trigger-draft-badge" data-theme={previewTheme}>
      <span className="sr-only">{LABELS[label]}</span>
      <svg aria-hidden="true" width={width} height="32" viewBox={`0 0 ${width} 32`}>
        <rect x="0.5" y="0.5" width={width - 1} height="31" rx="6" />
        <image href={pixelBrand.mark[previewTheme]} x="4" y="4" width="24" height="24" />
        <text x="38" y="21" textLength={textLength} lengthAdjust="spacingAndGlyphs">
          {LABELS[label]}
        </text>
      </svg>
      <span aria-hidden="true">
        <Badge tone="muted">Draft</Badge>
      </span>
    </span>
  );
}

export function BadgePreview({ url, label }: { readonly url: string; readonly label: string }) {
  const variant = (theme: 'light' | 'dark') => {
    const value = new URL(url);
    value.searchParams.set('theme', theme);
    return value.toString();
  };
  return (
    <div className="trigger-badge-previews">
      {(['light', 'dark'] as const).map((theme) => (
        <figure key={theme} className={`trigger-badge-preview trigger-badge-preview--${theme}`}>
          <img height="28" src={variant(theme)} alt={label} referrerPolicy="no-referrer" />
          <figcaption>{theme === 'light' ? 'Light' : 'Dark'}</figcaption>
        </figure>
      ))}
    </div>
  );
}
