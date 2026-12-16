import { useState, type ReactNode } from 'react';
import { Button } from '../ui/Button';
import { IconChevronDownOutline14, IconCloseOutline16 } from '../ui/icons';
import { Popover } from '../ui/Popover';
import styles from './WarmPools.module.css';

export function WarmPoolDetails({
  label,
  context,
  title = label,
  children,
}: {
  readonly label: string;
  readonly context?: string | undefined;
  readonly title?: string;
  readonly children: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const name = context ? `${label} — ${context}` : label;
  return (
    <Popover
      open={open}
      onClose={() => setOpen(false)}
      label={name}
      side="bottom"
      align="start"
      placement={styles.triggerPlacement}
      cardClassName={styles.details}
      anchor={(props) => (
        <Button
          {...props}
          size="sm"
          aria-label={name}
          placement={styles.triggerPlacement}
          onClick={() => setOpen(!open)}
        >
          <span className={styles.compactLabel}>{label}</span>
          <IconChevronDownOutline14 />
        </Button>
      )}
    >
      <header className={styles.header}>
        <strong>{title}</strong>
        <Button
          size="sm"
          icon={<IconCloseOutline16 />}
          aria-label="Close"
          onClick={() => setOpen(false)}
        />
      </header>
      {children}
    </Popover>
  );
}
