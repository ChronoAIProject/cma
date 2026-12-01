import type { TriggerButtonLabel, TriggerTheme } from '@cma/client';
import { ready } from '../assets/brand/pixel/motions/ready/assets';
import { useBrandTheme } from '../brand/AgentMascot';
import { LABELS } from './model';

export function DraftBadge({
  label,
  theme,
}: {
  readonly label: TriggerButtonLabel;
  readonly theme: TriggerTheme;
}) {
  const appearance = useBrandTheme();
  const previewTheme = theme === 'auto' ? appearance : theme;
  return (
    <span className="trigger-draft-badge" data-theme={previewTheme}>
      <img width="20" height="20" src={ready[previewTheme].posters[32]} alt="" />
      {LABELS[label]}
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
