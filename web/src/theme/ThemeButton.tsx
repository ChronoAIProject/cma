import { useBrandTheme } from '../brand/AgentMascot';
import { Button } from '../ui/Button';
import { IconDarkOutline16, IconLightOutline16 } from '../ui/icons';
import { setAppearance } from './appearance';

export function ThemeButton({ placement }: { readonly placement: string }) {
  const dark = useBrandTheme() === 'dark';
  const next = dark ? 'light' : 'dark';
  const label = `Switch to ${next} theme`;
  return (
    <Button
      size="sm"
      placement={placement}
      aria-label={label}
      title={label}
      icon={dark ? <IconLightOutline16 /> : <IconDarkOutline16 />}
      onClick={() => setAppearance(next)}
    />
  );
}
