import { Profiler, type ReactElement } from 'react';
import { render, screen } from '@testing-library/react';

// Inspect each committed DOM, including one replaced before a final assertion could run.
export function renderWatchingCancellations(ui: ReactElement, flashes: string[], phase: string) {
  return render(
    <Profiler
      id={phase}
      onRender={() => {
        for (const notice of screen.queryAllByText(
          /\bcancell?ed\b|response interrupted|work was interrupted/i,
        )) {
          flashes.push(phase + ': ' + notice.textContent);
        }
      }}
    >
      {ui}
    </Profiler>,
  );
}
