import { useState, type ReactNode } from 'react';
import { Button } from '../ui/Button';
import { Popover } from '../ui/Popover';
import { IconCloseOutline16 } from '../ui/icons';
import styles from './SettingPopover.module.css';

export function SettingPopover({
  label,
  trigger,
  title,
  children,
}: {
  readonly label: string;
  readonly trigger: string;
  readonly title: string;
  readonly children: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  return (
    <Popover
      open={open}
      label={label}
      side="bottom"
      align="end"
      onClose={() => setOpen(false)}
      cardClassName={styles.panel}
      anchor={(props) => (
        <Button {...props} size="sm" aria-label={label} onClick={() => setOpen(!open)}>
          {trigger}
        </Button>
      )}
    >
      <div className={styles.title}>
        <strong>{title}</strong>
        <Button
          size="sm"
          aria-label={'Close ' + label}
          icon={<IconCloseOutline16 />}
          onClick={() => setOpen(false)}
        />
      </div>
      <div
        className={styles.content}
        onClick={(event) => {
          if (event.target instanceof Element && event.target.closest('a[href]')) setOpen(false);
        }}
      >
        {children}
      </div>
    </Popover>
  );
}
