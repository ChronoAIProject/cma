import { expect, test } from '@playwright/test';
import { expectReadableText } from './themeContrast';

for (const theme of ['light', 'dark'] as const) {
  test(`table scrolls within the catalogue at 390px in ${theme}`, async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 900 });
    await page.goto(`/_dev/components?theme=${theme}#Table`);
    await page.evaluate(() => document.fonts.ready.then(() => undefined));

    const table = page.getByRole('table', { name: 'Sample items', exact: true });
    await expect(table).toBeVisible();
    const widths = await table.evaluate((grid) => {
      const scrollport = grid.parentElement!;
      return {
        screen: window.innerWidth,
        document: document.documentElement.scrollWidth,
        catalogue: document.querySelector('main')!.scrollWidth,
        scrollport: scrollport.clientWidth,
        grid: scrollport.scrollWidth,
      };
    });
    expect(widths.document).toBeLessThanOrEqual(widths.screen);
    expect(widths.catalogue).toBeLessThanOrEqual(widths.screen);
    expect(widths.grid).toBeGreaterThan(widths.scrollport);
  });

  test(`empty table fits the catalogue at 390px in ${theme}`, async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 900 });
    await page.goto(`/_dev/components?theme=${theme}#Table`);
    await page.evaluate(() => document.fonts.ready.then(() => undefined));

    const region = page.getByRole('region', { name: 'Empty sample list', exact: true });
    const empty = region.getByRole('cell', { name: 'No items yet' });
    await expect(empty).toBeVisible();
    const geometry = await empty.evaluate((cell) => {
      const scrollport = cell.closest('[role="region"]')!;
      const range = document.createRange();
      range.selectNodeContents(cell);
      const text = range.getBoundingClientRect();
      const left = scrollport.getBoundingClientRect().left + scrollport.clientLeft;
      return {
        scrollWidth: scrollport.scrollWidth,
        clientWidth: scrollport.clientWidth,
        textLeft: text.left - left,
        textRight: text.right - left,
      };
    });
    expect(geometry.scrollWidth).toBeLessThanOrEqual(geometry.clientWidth);
    expect(geometry.textLeft).toBeGreaterThanOrEqual(0);
    expect(geometry.textRight).toBeLessThanOrEqual(geometry.clientWidth);
    await expect(region.getByRole('columnheader')).toHaveCount(1);
  });

  test(`every state of a read is readable at 390px in ${theme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
    await page.setViewportSize({ width: 390, height: 900 });
    await page.goto(`/_dev/components?theme=${theme}#ReadView`);
    await page.evaluate(() => document.fonts.ready.then(() => undefined));
    const example = page.locator('#ReadView');
    for (const text of await example.locator('.alert__title, .alert__body').all())
      await expectReadableText(text);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(
      390,
    );
  });

  test(`toolbar button has readable enabled text in ${theme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
    await page.setViewportSize({ width: 390, height: 900 });
    await page.goto(`/_dev/components?theme=${theme}#Button`);
    const button = page.locator('#Button').getByRole('button', { name: 'toolbar', exact: true });
    await expect(button).toBeEnabled();
    await expectReadableText(button);
    const restingFill = await button.evaluate(
      (element) => getComputedStyle(element).backgroundColor,
    );
    await button.hover();
    await expect(button).not.toHaveCSS('background-color', restingFill);
    await expectReadableText(button);
  });
}

test('shared collection examples respond to keyboard and pointer input', async ({ page }) => {
  await page.goto('/_dev/components');

  const reviewers = page.locator('#ComboBox');
  const search = reviewers.getByRole('combobox', { name: 'Find a reviewer' });
  await search.fill('neither');
  await expect(reviewers.getByRole('status')).toHaveText('No reviewers match');
  await search.fill('a');
  await expect(reviewers.getByRole('option', { name: 'Sam (unavailable)' })).toHaveAttribute(
    'aria-disabled',
    'true',
  );
  await search.press('ArrowDown');
  await search.press('Enter');
  await expect(search).toHaveValue('Alex');
  await expect(reviewers.getByRole('listbox')).toBeHidden();

  const command = page.locator('#CommandListBox').getByRole('option', { name: '/review' });
  await command.click();
  await expect(command).toHaveAttribute('aria-selected', 'true');

  const manualTabs = page.locator('#TabList');
  const activity = manualTabs.getByRole('tab', { name: 'Activity' });
  await manualTabs.getByRole('tab', { name: 'Overview' }).press('ArrowRight');
  await expect(activity).toBeFocused();
  await expect(activity).toHaveAttribute('aria-selected', 'false');
  await activity.press('Enter');
  await expect(manualTabs.getByRole('tabpanel')).toHaveText('Recent workspace activity');

  const tree = page.locator('#TreeGroup').getByRole('tree', { name: 'Documents' });
  const workspace = tree.getByRole('group', { name: 'Workspace' });
  await workspace.getByRole('treeitem', { name: 'Draft' }).press('ArrowDown');
  await expect(workspace.getByRole('treeitem', { name: 'Review' })).toBeFocused();

  await page.getByRole('button', { name: 'Sharing details' }).hover();
  await expect(page.getByRole('tooltip')).toHaveText('Only people with access can open this item.');
});

test('ActionButton demonstrates an unknown result and a separate reconciliation', async ({
  page,
}) => {
  await page.goto('/_dev/components#ActionButton');
  const sample = page.locator('#ActionButton');
  const start = sample.getByRole('button', { name: 'Start save', exact: true });
  await start.press('Enter');
  await sample.getByRole('button', { name: 'Mark result unknown' }).press('Enter');
  await expect(sample.getByRole('alert')).toHaveText('Sample result unknown');
  await expect(start).toBeDisabled();
  await sample.getByRole('button', { name: 'Reconcile sample' }).press('Enter');
  const checking = sample.getByRole('button', { name: 'Checking result…' });
  await expect(checking).toHaveAttribute('aria-busy', 'true');
  await sample.getByRole('button', { name: 'Confirm saved result' }).press('Enter');
  await expect(sample.getByRole('status')).toHaveText('Sample save confirmed');
  await expect(start).toBeEnabled();
});

test('Form exposes a visible label and reports a native keyboard submission', async ({ page }) => {
  await page.goto('/_dev/components#Form');
  const sample = page.locator('#Form');
  await expect(sample.locator('label')).toHaveText('Example project name');
  await expect(sample.locator('label')).toBeVisible();
  const field = sample.getByRole('textbox', { name: 'Example project name' });
  await field.press('Enter');
  await expect(sample.getByText(/^Saved sample project/)).toHaveCount(0);
  await field.fill('Field notes');
  await field.press('Enter');
  await expect(sample.getByText('Saved sample project “Field notes”')).toBeVisible();
  const search = sample.getByRole('searchbox', { name: 'Search saved project' });
  await search.fill('missing');
  await expect(sample.getByText('No matching saved project')).toBeVisible();
  await sample.getByRole('button', { name: 'Clear search' }).press('Enter');
  await expect(search).toHaveValue('');
  await expect(sample.getByText('Saved sample project “Field notes”')).toBeVisible();
});

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`Popover stays usable near the viewport edge at ${width}px in ${theme}`, async ({
      page,
    }) => {
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.setViewportSize({ width, height: 900 });
      await page.goto(`/_dev/components?theme=${theme}`);
      const trigger = page.getByRole('button', { name: 'Toggle popover', exact: true });
      const card = page.getByRole('dialog', { name: 'Example popover' });
      const done = card.getByRole('button', { name: 'Done', exact: true });
      const positioner = page.locator('.popover-positioner').filter({ has: card });

      const openAt = async (top: number) => {
        await trigger.evaluate(async (element, offset) => {
          if (!element.closest('main'))
            throw new Error('The Popover trigger must be inside the catalogue.');
          element.focus({ preventScroll: true });
          window.scrollBy({
            top: element.getBoundingClientRect().top - offset,
            behavior: 'instant',
          });
          // Let the scroll event settle before opening an overlay that dismisses on scroll.
          await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
        }, top);
        await expect.poll(async () => Math.round((await trigger.boundingBox())?.y ?? -1)).toBe(top);
        await page.keyboard.press('Enter');
        await expect(done).toBeFocused();
      };
      const expectUsableCard = async (side: 'top' | 'bottom') => {
        await expect(positioner).toHaveAttribute('data-placement', side);
        await expect(positioner).toHaveCSS('box-shadow', /rgba?\(/);
        await expect(positioner).toHaveCSS('overflow-y', 'auto');
        await expect
          .poll(async () =>
            done.evaluate((element) => {
              const bounds = element.getBoundingClientRect();
              const x = bounds.left + bounds.width / 2;
              return [bounds.top + 1, bounds.bottom - 1].every((y) =>
                element.contains(document.elementFromPoint(x, y)),
              );
            }),
          )
          .toBe(true);
      };

      await openAt(18);
      await expectUsableCard('bottom');
      await page.setViewportSize({ width, height: 640 });
      await expectUsableCard('bottom');
      await page.keyboard.press('Escape');
      await expect(card).toBeHidden();
      await expect(trigger).toBeFocused();
      await openAt(240);
      await expectUsableCard('top');
    });

    test(`Picker dismissal and styles at ${width}px in ${theme}`, async ({ page }) => {
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.setViewportSize({ width, height: 900 });
      await page.goto(`/_dev/components?theme=${theme}`);
      const examples = page.locator('#Picker');
      for (const searchable of [false, true]) {
        const trigger = examples.getByRole('button', {
          name: searchable ? /^Find a sort order/ : /^Sort order/,
        });
        const popup = page.locator('.picker__popup');
        const list = popup.getByRole('listbox');
        const search = page.getByRole('textbox', { name: 'Search find a sort order', exact: true });
        const open = async () => {
          await trigger.scrollIntoViewIfNeeded();
          await trigger.press('Enter');
          await expect(list).toBeVisible();
          if (searchable) await expect(search).toBeFocused();
          else await expect(list.getByRole('option', { selected: true })).toBeFocused();
        };

        // Record the actual neighbours of this trigger in the catalogue's tab order.
        for (const key of ['Tab', 'Shift+Tab'] as const) {
          await trigger.focus();
          await page.keyboard.press(key);
          const neighbour = await page.locator(':focus').elementHandle();
          expect(neighbour).toBeTruthy();
          await open();
          await page.keyboard.press(key);
          await expect(list).toBeHidden();
          expect(await neighbour?.evaluate((node) => node === document.activeElement)).toBe(true);

          await open();
          await page.keyboard.press('ArrowDown');
          await page.keyboard.press('Escape');
          await page.keyboard.press(key);
          await expect(list).toBeHidden();
          expect(await neighbour?.evaluate((node) => node === document.activeElement)).toBe(true);
        }

        await open();
        const triggerWidth = await trigger.evaluate(
          (element) => element.getBoundingClientRect().width,
        );
        const popupTriggerWidth = await popup.evaluate((element) =>
          Number.parseFloat(getComputedStyle(element).getPropertyValue('--trigger-width')),
        );
        expect(popupTriggerWidth).toBeCloseTo(triggerWidth);
        await expect(popup).not.toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
        await expect(popup).toHaveCSS('border-top-width', '1px');
        await expect(popup).toHaveCSS('padding-top', '6px');
        const disabled = list.getByRole('option', { name: /Priority/ });
        await expect(disabled).toHaveAttribute('aria-disabled', 'true');
        await expect(disabled).toHaveText('Priority No priorities assigned');
        await expect(disabled).toHaveCSS('padding-left', '10px');
        await expect(disabled).toHaveCSS('min-height', '40px');
        if (searchable) {
          await search.fill('Name');
          await page.keyboard.press('ArrowDown');
          const highlighted = list.getByRole('option', { name: 'Name', exact: true });
          await expect(highlighted).toHaveAttribute('data-focus-visible', 'true');
          await expect(highlighted).not.toHaveCSS('box-shadow', 'none');
        }
        await page.keyboard.press('Escape');
        await expect(list).toBeHidden();
        await expect(trigger).toBeFocused();

        await open();
        const next = searchable ? 'Recent' : 'Name';
        await list.getByRole('option', { name: next, exact: true }).click();
        await expect(list).toBeHidden();
        await expect(trigger).toBeFocused();
        await expect(trigger).toHaveText(next);

        await open();
        const outside = page
          .locator('#Button')
          .getByRole('button', { name: 'Primary', exact: true });
        await outside.click();
        await expect(list).toBeHidden();
        await expect(outside).toBeFocused();
      }
    });

    test(`catalogue at ${String(width)}px in ${theme}`, async ({ page }) => {
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.setViewportSize({ width, height: 900 });
      await page.goto(`/_dev/components?theme=${theme}`);
      await expect(
        page.getByRole('heading', { name: 'Component catalogue', exact: true }),
      ).toBeVisible();
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await page.evaluate(() => document.fonts.ready.then(() => undefined));

      const samples = page.locator('#Button');
      const button = samples.getByRole('button', { name: 'Primary', exact: true });
      await page.locator('a[href="#Button"]').press('Enter');
      await page.keyboard.press('Tab');
      await expect(button).toBeFocused();
      await expect(button).toHaveCSS('outline-style', 'none');
      await expect(button).not.toHaveCSS('box-shadow', 'none');
      await expect(samples.getByRole('button', { name: 'Disabled' })).toBeDisabled();
      await test.info().attach('buttons-focused', {
        body: await samples.screenshot({ animations: 'disabled' }),
        contentType: 'image/png',
      });

      const modal = page.getByRole('button', { name: 'Open dialog', exact: true });
      await modal.press('Enter');
      await expect(page.getByRole('dialog', { name: 'Example dialog' })).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(modal).toBeFocused();

      const action = page.locator('#ActionButton');
      await action.getByRole('button', { name: 'Start save' }).press('Enter');
      await expect(action.getByRole('button', { name: 'Saving…' })).toHaveAttribute(
        'aria-busy',
        'true',
      );
      await action.getByRole('button', { name: 'Reject' }).press('Enter');
      await expect(action.getByRole('alert')).toHaveText('Could not save sample');

      const menu = page.getByRole('button', { name: 'Open menu', exact: true });
      await menu.evaluate((button) =>
        button.scrollIntoView({ block: 'center', behavior: 'instant' }),
      );
      await menu.focus();
      await expect(menu).toBeFocused();
      await page.keyboard.press('Enter');
      const choices = page.getByRole('menu', { name: 'Example menu', exact: true });
      await expect(choices).toBeVisible();
      await expect(choices.getByRole('menuitemradio', { name: /Publish/ })).toHaveAttribute(
        'aria-disabled',
        'true',
      );
      await page.keyboard.press('Escape');
      await expect(menu).toBeFocused();

      const search = page.locator('#ShareRecipientSearch');
      const query = search
        .getByRole('combobox', { name: 'Find share recipients', exact: true })
        .and(search.locator('input:enabled'));
      await query.fill('pending');
      await expect(search.getByText('Finding people…')).toBeVisible();
      await query.fill('failed');
      await expect(search.getByRole('alert')).toBeVisible();
      await query.fill('sample');
      await expect(search.getByText('Sample Reviewer')).toBeVisible();
      expect(await page.locator('main').evaluate((main) => main.scrollWidth)).toBeLessThanOrEqual(
        width,
      );
    });
  }
}

test('catalogue menus stay open after keyboard navigation scrolls the trigger into view', async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 900 });
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.goto('/_dev/components');
  await page.locator('a[href="#Menu"]').press('Enter');

  for (const [buttonLabel, menuLabel, choice] of [
    ['Open menu', 'Example menu', 'Remove'],
    ['Open menu rows', 'Example menu rows', 'Down'],
  ]) {
    const button = page.getByRole('button', { name: buttonLabel, exact: true });
    const menu = page.getByRole('menu', { name: menuLabel, exact: true });
    await button.evaluate((trigger) => {
      trigger.focus({ preventScroll: true });
      window.scrollTo({ top: 0, behavior: 'instant' });
      // Queue the same ancestor scroll as keyboard focus, in the opening key's frame.
      trigger.addEventListener(
        'keydown',
        () => trigger.scrollIntoView({ block: 'center', behavior: 'instant' }),
        { once: true },
      );
    });
    await page.keyboard.press('Enter');
    await expect(menu).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(menu).toBeHidden();
    await expect(button).toBeFocused();

    await page.keyboard.press('Enter');
    await menu.getByRole('menuitemradio', { name: choice, exact: true }).click();
    await expect(menu).toBeHidden();
    await expect(button).toBeFocused();

    await button.evaluate((trigger) => {
      window.scrollTo({ top: 0, behavior: 'instant' });
      // Simulate focus scrolling that is still moving when the menu reopens.
      trigger.addEventListener(
        'keydown',
        () => trigger.scrollIntoView({ block: 'center', behavior: 'smooth' }),
        { once: true },
      );
    });
    await page.keyboard.press('Enter');
    await expect(menu.getByRole('menuitemradio', { name: choice, exact: true })).toBeChecked();
    await page.locator('#Menu').getByRole('heading', { name: 'Menu', exact: true }).click();
    await expect(menu).toBeHidden();
  }
});
for (const width of [390, 1440]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`foundation keeps geometry and safe copy at ${width}px in ${theme}`, async ({ page }) => {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.goto(`/_dev/components?view=environment&theme=${theme}`);
      await page.evaluate(() => document.fonts.ready.then(() => undefined));
      const tasks = page.getByRole('region', { name: 'Tasks', exact: true });
      const workspaces = page.getByRole('heading', { name: 'Workspaces' });
      const states = page.getByRole('group', { name: 'Task states' });
      const heading = page.getByRole('heading', { name: 'Research workspace', level: 1 });
      const action = page.getByRole('button', { name: 'New task', exact: true }).first();
      const layout = () =>
        Promise.all([heading, action, tasks, workspaces].map((item) => item.boundingBox()));
      const ready = await layout();
      expect(ready.every(Boolean)).toBe(true);
      const body = page.locator('body');
      const progress = tasks.getByRole('status');
      for (const state of ['Ready', 'Loading', 'Empty', 'Error', 'Refresh']) {
        await states.getByRole('button', { name: state, exact: true }).click();
        const exposed = await body.evaluate((root) =>
          [
            // Include hidden descriptions and live text, plus metadata used for names and tooltips.
            document.body.innerText,
            root.textContent,
            ...Array.from(
              root.querySelectorAll('[title], [aria-label], [aria-description]'),
              (node) =>
                ['title', 'aria-label', 'aria-description'].map((name) => node.getAttribute(name)),
            ),
          ]
            .flat()
            .join('\n'),
        );
        expect(
          exposed + '\n' + (await body.ariaSnapshot()),
          'safe copy during ' + state,
        ).not.toMatch(
          /RAW_REVIEW_ERROR|AG-UI|agent-internal-environment|chrono-llm-public|ornn-api|\b[a-z0-9]{32}\b/i,
        );
        await expect(page.getByText('Project workspace', { exact: true })).toBeVisible();
        if (state === 'Loading') await expect(progress).toHaveAccessibleName('Loading tasks');
        else if (state === 'Empty') await expect(tasks.getByText('No tasks yet')).toBeVisible();
        else if (state === 'Error') {
          await expect(tasks.getByRole('alert')).toHaveText(/^Couldn’t load tasks\s*Try again$/);
          await expect(tasks.getByRole('button', { name: 'Try again', exact: true })).toBeVisible();
        } else {
          await expect(tasks.getByRole('link', { name: 'Review the project notes' })).toBeVisible();
          await expect(progress).toHaveCount(0);
        }
        expect(await layout()).toEqual(ready);
      }
      await expect(action).toHaveCSS('height', width === 390 ? '44px' : '36px');
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);

      await page.goto(`/_dev/components?theme=${theme}#Switch`);
      const toggle = page.getByRole('switch', { name: 'Activity updates' });
      await expect(toggle).toHaveAccessibleDescription('Show updates for tasks in this workspace.');
      await toggle.press('Space');
      await expect(toggle).toBeChecked();
      await expect(toggle).toBeFocused();
      await expect(page.getByRole('switch', { name: 'Workspace reminders' })).toBeDisabled();

      const checkbox = page.getByRole('checkbox', { name: 'Include all tasks' });
      await expect(checkbox).toHaveJSProperty('indeterminate', true);
      await checkbox.click();
      await expect(checkbox).toBeChecked();
      await expect(checkbox).toHaveJSProperty('indeterminate', false);
      const notes = page.getByRole('textbox', { name: 'Task notes' });
      const { neutralBorder, focusRing } = await page.evaluate(() => {
        const swatch = document.createElement('span');
        swatch.hidden = true;
        swatch.style.color = 'var(--dsw-alias-border-l2)';
        swatch.style.boxShadow = 'var(--dsw-specific-task-focus-ring)';
        document.body.append(swatch);
        const { color, boxShadow } = getComputedStyle(swatch);
        swatch.remove();
        return { neutralBorder: color, focusRing: boxShadow };
      });
      await expect(notes).toHaveCSS('border-top-color', neutralBorder);
      await expect(notes).toHaveCSS('box-shadow', 'none');
      await notes.press('Tab');
      await page.keyboard.press('Shift+Tab');
      await expect(notes).toBeFocused();
      expect(focusRing).not.toBe('none');
      await expect(notes).toHaveCSS('box-shadow', focusRing);
      await expect(notes).toHaveCSS('border-top-color', neutralBorder);
      await notes.fill('Ready to share.');
      await expect(notes).toHaveValue('Ready to share.');
      const invalid = page.getByRole('textbox', { name: 'Review summary' });
      await expect(invalid).toHaveAttribute('aria-invalid', 'true');
      await expect(invalid).toHaveAccessibleDescription(
        'Summarize the result. Use a complete sentence.',
      );
      await expect(page.getByRole('textbox', { name: 'Saved notes' })).toHaveAttribute('readonly');
      await expect(page.getByRole('textbox', { name: 'Archived notes' })).toBeDisabled();
    });
  }
}

test('keyboard focus stays in place when a read recovers', async ({ page }) => {
  await page.goto('/_dev/components#ReadView');
  const sample = page.locator('#ReadView [data-state="Recovers after a press"]');
  const retry = sample.getByRole('button', { name: 'Try again: sample' });
  await retry.focus();
  await page.keyboard.press('Enter');
  await expect(sample.getByText('A sample value that stays on screen.')).toBeVisible();
  await expect(retry).toHaveCount(0);
  await expect(sample.getByText('The sample loaded.')).toBeFocused();
});
