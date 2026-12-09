import { createRoot } from 'react-dom/client';
import { useEffect, useState } from 'react';
import { Button } from '../ui/Button';
import { DocumentTitleScope, useDocumentTitle } from '../ui/useDocumentTitle';
import { applyAppearance } from '../theme/appearance';
import { controlExamples } from './controls';
import { collectionExamples } from './collections';
import { feedbackExamples } from './feedback';
import { overlayExamples } from './overlays';
import { iconExamples } from './icons';
import '../styles/tokens.css';
import '../styles/design-platform.css';
import '../styles/effects-typography.css';
import '../styles/scrollbar.css';
import '../styles/base.css';
import '../styles/components.css';
import './catalogue.css';

const groups = [
  { label: 'Controls', examples: controlExamples },
  { label: 'Collections and navigation', examples: collectionExamples },
  { label: 'Overlays', examples: overlayExamples },
  { label: 'Status and layout', examples: feedbackExamples },
  { label: 'Assets', examples: iconExamples },
];

function Catalogue() {
  const [theme, setTheme] = useState(initialTheme);
  useDocumentTitle('Component catalogue', 'task');

  function selectTheme(next: 'light' | 'dark') {
    const url = new URL(window.location.href);
    url.searchParams.set('theme', next);
    window.history.replaceState(null, '', url);
    applyAppearance(next);
    setTheme(next);
  }

  useEffect(() => {
    // The HTML arrives before React renders the anchors for direct screenshot URLs.
    const id = window.location.hash.slice(1);
    document.getElementById(id)?.scrollIntoView();
  }, []);

  return (
    <main className="catalogue">
      <header className="catalogue-header">
        <h1>Component catalogue</h1>
        <div className="catalogue-row" role="group" aria-label="Theme">
          <Button
            size="sm"
            variant="outline"
            aria-pressed={theme === 'light'}
            onClick={() => selectTheme('light')}
          >
            Light
          </Button>
          <Button
            size="sm"
            variant="outline"
            aria-pressed={theme === 'dark'}
            onClick={() => selectTheme('dark')}
          >
            Dark
          </Button>
        </div>
      </header>
      <nav aria-label="Components" className="catalogue-index">
        {groups.map(({ label, examples }) => (
          <div key={label}>
            <h2>{label}</h2>
            <ul>
              {examples.map(({ name }) => (
                <li key={name}>
                  <a href={`#${name}`}>{name}</a>
                </li>
              ))}
            </ul>
          </div>
        ))}
      </nav>
      {groups.flatMap(({ examples }) =>
        examples.map(({ name, render: Sample }) => (
          <section
            key={name}
            id={name}
            aria-labelledby={`${name}-heading`}
            tabIndex={-1}
            className="catalogue-section"
          >
            <h2 id={`${name}-heading`}>{name}</h2>
            <Sample />
          </section>
        )),
      )}
    </main>
  );
}

function initialTheme() {
  return new URLSearchParams(window.location.search).get('theme') === 'dark' ? 'dark' : 'light';
}

const container = document.getElementById('root');
if (!container) throw new Error('Component catalogue root is missing');
applyAppearance(initialTheme());
createRoot(container).render(
  <DocumentTitleScope visible>
    <Catalogue />
  </DocumentTitleScope>,
);
