import { Button } from '../ui/Button';
import { useEffect, useRef, useState } from 'react';
import { Menu } from '../ui/Menu';
import {
  IconCodeBracketsOutline16,
  IconFileOutline16,
  IconGlobeOutline16,
  IconSearchOutline16,
  IconTableOutline16,
  IconChevronDownOutline14,
} from '../ui/icons';

import { taskTemplates, type TaskTemplateId } from './taskTemplateModel';
const icons = {
  research: <IconSearchOutline16 />,
  spreadsheet: <IconTableOutline16 />,
  document: <IconFileOutline16 />,
  website: <IconGlobeOutline16 />,
  code: <IconCodeBracketsOutline16 />,
};
const starterCopy = {
  research: { title: 'Research', caption: 'Sources & summary' },
  spreadsheet: { title: 'Analyze data', caption: 'CSV or sheet' },
  document: { title: 'Write a doc', caption: 'Brief or report' },
  website: { title: 'Build a site', caption: 'Preview in sandbox' },
  code: { title: 'Code', caption: 'Repo & pull request' },
};

export function TaskTemplates({
  onSelect,
  presentation = 'expanded',
}: {
  readonly onSelect: (id: TaskTemplateId) => void;
  readonly presentation?: 'expanded' | 'menu';
}) {
  const [open, setOpen] = useState(false);
  const openingFrame = useRef<number | undefined>(undefined);
  useEffect(() => {
    return () => {
      if (openingFrame.current !== undefined) cancelAnimationFrame(openingFrame.current);
      openingFrame.current = undefined;
    };
  }, [presentation]);

  if (presentation === 'menu')
    return (
      <Menu
        open={open}
        label="Task templates"
        onClose={() => setOpen(false)}
        anchor={
          <Button
            placement="task-home__template-chip"
            variant="outline"
            aria-haspopup="menu"
            aria-expanded={open}
            onClick={(event) => {
              if (open) {
                setOpen(false);
                return;
              }
              if (openingFrame.current !== undefined) return;
              const trigger = event.currentTarget;
              if (!trigger.scrollIntoView) {
                setOpen(true);
                return;
              }
              const focused = trigger.ownerDocument.activeElement;
              // Focusing the trigger can scroll the composer just before activation.
              // Deliver that scroll before the popover starts dismissing on scroll.
              trigger.scrollIntoView({
                block: 'nearest',
                inline: 'nearest',
                behavior: 'instant',
              });
              openingFrame.current = requestAnimationFrame(() => {
                openingFrame.current = undefined;
                if (trigger.isConnected && trigger.ownerDocument.activeElement === focused) {
                  setOpen(true);
                }
              });
            }}
          >
            Templates <IconChevronDownOutline14 />
          </Button>
        }
        items={taskTemplates.map(({ id, name }) => ({ id, label: name, icon: icons[id] }))}
        onSelect={(id) => {
          const selected = taskTemplates.find((template) => template.id === id);
          if (selected) onSelect(selected.id);
          setOpen(false);
        }}
      />
    );
  return (
    <div className="task-home__templates" role="group" aria-label="Task templates">
      <p className="task-home__section-label">Start from</p>
      {taskTemplates.map(({ id }) => (
        <Button
          key={id}
          placement="task-home__template"
          variant="outline"
          icon={icons[id]}
          aria-label={starterCopy[id].title}
          aria-description={starterCopy[id].caption}
          onClick={() => onSelect(id)}
        >
          {starterCopy[id].title}
          <small aria-hidden="true">{starterCopy[id].caption}</small>
        </Button>
      ))}
    </div>
  );
}
