import './SectionNavigation.css';

interface SectionLink {
  readonly id: string;
  readonly label: string;
  readonly href: string;
}

export function SectionNavigation({
  label,
  items,
  current,
  onNavigate,
}: {
  readonly label: string;
  readonly items: readonly SectionLink[];
  readonly current: string;
  readonly onNavigate: (href: string) => void;
}) {
  return (
    <nav className="section-navigation" aria-label={label}>
      <ul>
        {items.map((item) => (
          <li key={item.id}>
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
          </li>
        ))}
      </ul>
    </nav>
  );
}
