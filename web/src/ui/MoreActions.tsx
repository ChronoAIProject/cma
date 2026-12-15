import { useState, type Ref } from 'react';
import { Menu, type MenuEntry } from './Menu';
import { Button, type ButtonSize } from './Button';
import { IconEllipsisOutline16 } from './icons';

/**
 * The overflow for a header's actions — the shared style contracts
 *
 * A header holds at most one primary and one secondary action; everything
 * else, including anything destructive, waits here, where an unavailable row
 * keeps its place and says why (§12.3).
 */
export function MoreActions({
  items,
  onSelect,
  label = 'More actions',
  anchorRef,
  size = 'sm',
}: {
  readonly items: readonly MenuEntry[];
  readonly onSelect: (id: string) => void;
  readonly label?: string;
  readonly anchorRef?: Ref<HTMLButtonElement>;
  readonly size?: ButtonSize;
}) {
  const [open, setOpen] = useState(false);
  if (items.length === 0) return null;
  return (
    <Menu
      open={open}
      align="end"
      label={label}
      items={items}
      onClose={() => setOpen(false)}
      onSelect={(id) => {
        setOpen(false);
        onSelect(id);
      }}
      anchor={
        <Button
          ref={anchorRef}
          size={size}
          variant="outline"
          icon={<IconEllipsisOutline16 />}
          aria-label={label}
          aria-haspopup="menu"
          aria-expanded={open}
          onClick={() => setOpen((wasOpen) => !wasOpen)}
        />
      }
    />
  );
}
