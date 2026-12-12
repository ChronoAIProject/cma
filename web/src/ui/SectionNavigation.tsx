import './SectionNavigation.css';

interface SectionLink {
  readonly id: string;
  readonly label: string;
  readonly href: string;
}

interface SectionEntry extends SectionLink {
  /** Second-level links, listed while this section or one of them is current. */
  readonly children?: readonly SectionLink[];
}

export function SectionNavigation({
  label,
  items,
  current,
  onNavigate,
}: {
  readonly label: string;
  readonly items: readonly SectionEntry[];
  /** The id of the current link, at either level. Ids are unique across both levels. */
  readonly current: string;
  readonly onNavigate: (href: string) => void;
}) {
  const link = (item: SectionLink) => (
    <a
      href={item.href}
      aria-current={item.id === current ? 'page' : undefined}
      onClick={(event) => {
        if (
          event.defaultPrevented ||
          event.button !== 0 ||
          event.metaKey ||
          event.ctrlKey ||
          event.shiftKey ||
          event.altKey
        )
          return;
        event.preventDefault();
        if (current !== item.id) onNavigate(item.href);
      }}
    >
      {item.label}
    </a>
  );
  return (
    <nav className="section-navigation" aria-label={label}>
      <ul>
        {items.map((item) => {
          const children = item.children ?? [];
          const open = item.id === current || children.some((child) => child.id === current);
          return (
            <li key={item.id}>
              {link(item)}
              {open && children.length > 0 ? (
                <ul aria-label={item.label}>
                  {children.map((child) => (
                    <li key={child.id}>{link(child)}</li>
                  ))}
                </ul>
              ) : null}
            </li>
          );
        })}
      </ul>
    </nav>
  );
}
