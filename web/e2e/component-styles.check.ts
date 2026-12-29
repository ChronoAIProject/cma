import { expect, test, type Locator, type Page } from '@playwright/test';
import { expectNoShadow, paintedLayers } from './helpers/shadow';

/*
 * What the shared controls look like, measured on the painted page.
 *
 * Every value here is one a person can see: a height, an edge, a ring, a motion
 * that stops on request. Nothing refers to a class or a stylesheet, so the way
 * these styles are written can change underneath and this file still decides
 * whether the result is the same.
 */

const CLEAR = 'rgba(0, 0, 0, 0)';

async function open(page: Page, example: string, width = 1440) {
  await page.setViewportSize({ width, height: 900 });
  await page.goto(`/_dev/components?example=${example}`);
  const region = page.getByRole('region', { name: example, exact: true });
  await expect(region).toBeVisible();
  await page.evaluate(() => document.fonts.ready.then(() => undefined));
  return region;
}

/** What the browser computes for a token, so a colour is compared and never typed. */
function painted(page: Page, property: string, token: string) {
  return page.evaluate(
    ([property, token]) => {
      if (getComputedStyle(document.body).getPropertyValue(token).trim() === '')
        throw new Error(`${token} is not defined.`);
      const swatch = document.createElement('span');
      swatch.style.setProperty(property, `var(${token})`);
      document.body.append(swatch);
      const value = getComputedStyle(swatch).getPropertyValue(property);
      swatch.remove();
      return value;
    },
    [property, token] as const,
  );
}

/** The motions running on an element and everything it draws, pseudo-elements included. */
function motions(element: Locator) {
  return element.evaluate((node) =>
    node.getAnimations({ subtree: true }).map((animation) => {
      const effect = animation.effect as KeyframeEffect;
      const { duration, iterations } = effect.getTiming();
      return { duration, endless: iterations === Infinity };
    }),
  );
}

/** Let a change begin, and wait until it has run to its end. */
function atRest(element: Locator) {
  return element.evaluate(async (node) => {
    await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
    await Promise.allSettled(node.getAnimations().map(({ finished }) => finished));
  });
}

/** Every property that changes over time from now on, with the milliseconds each change took. */
function gradualChanges(element: Locator) {
  return element.evaluateHandle((node) => {
    const changes: Record<string, number[]> = {};
    const times = (event: Event) => {
      const { propertyName, pseudoElement } = event as TransitionEvent;
      const property = propertyName.replace(/^(border|background).*-color$/, '$1');
      return event.target === node && !pseudoElement ? (changes[property] ??= []) : [];
    };
    node.addEventListener('transitionrun', times);
    node.addEventListener('transitionend', (event) => {
      const took = Math.round((event as TransitionEvent).elapsedTime * 1000);
      const seen = times(event);
      if (!seen.includes(took)) seen.push(took);
    });
    return changes;
  });
}

/** The colour in the middle of an element, read from the picture and not from its styles. */
async function drawnColour(page: Page, element: Locator) {
  const { x, y, width, height } = (await element.boundingBox())!;
  const clip = { x: Math.floor(x + width / 2), y: Math.floor(y + height / 2), width: 1, height: 1 };
  const picture = await page.screenshot({ clip });
  return page.evaluate(async (encoded) => {
    const png = Uint8Array.from(atob(encoded), (character) => character.charCodeAt(0));
    const bitmap = await createImageBitmap(new Blob([png], { type: 'image/png' }));
    const context = new OffscreenCanvas(1, 1).getContext('2d')!;
    context.drawImage(bitmap, 0, 0);
    return [...context.getImageData(0, 0, 1, 1).data];
  }, picture.toString('base64'));
}

/** The same reading for a token, so that both colours come from a picture. */
async function drawnToken(page: Page, token: string) {
  const swatch = await page.evaluateHandle((token) => {
    const node = document.createElement('span');
    node.style.cssText = `position: fixed; inset: 0 auto auto 0; z-index: 9999; width: 10px; height: 10px; background: var(${token})`;
    node.dataset.swatch = token;
    return document.body.appendChild(node);
  }, token);
  const colour = await drawnColour(page, page.locator(`[data-swatch="${token}"]`));
  await swatch.evaluate((node) => node.remove());
  return colour;
}

/** Equal to the pixel. Text is not equally wide on every system, so an edge can fall between two. */
const expectNear = (actual: number, expected: number) =>
  expect(Math.abs(actual - expected), `${actual} instead of ${expected}`).toBeLessThanOrEqual(1);

const parent = (element: Locator) => element.locator('xpath=..');

/** Waits until the browser itself reports a state such as `:hover`. */
const expectState = (element: Locator, state: string) =>
  expect.poll(() => element.evaluate((node, name) => node.matches(name), state), state).toBe(true);

/** The layers of its shadow that can be seen. */
const shadowOf = async (element: Locator) =>
  paintedLayers(await element.evaluate((node) => getComputedStyle(node).boxShadow));

/** Whether an image lies over its fill. A layer of `none` does not count. */
const washed = (element: Locator) =>
  element.evaluate((node) => getComputedStyle(node).backgroundImage.includes('gradient'));

test.describe('buttons', () => {
  for (const [width, responsive] of [
    [1440, 36],
    [390, 44],
  ] as const) {
    test(`keep the shared heights and corners at ${width}px`, async ({ page }) => {
      const buttons = await open(page, 'Button', width);
      const shape = (state: string, name: string) =>
        buttons
          .getByRole('figure', { name: state, exact: true })
          .getByRole('button', { name, exact: true })
          .evaluate((node) => {
            const { width, height } = node.getBoundingClientRect();
            const { borderTopLeftRadius: corner, boxSizing } = getComputedStyle(node);
            return { width, height, corner, boxSizing };
          });

      const box = { boxSizing: 'border-box' };
      expect(await shape('Default', 'Primary')).toMatchObject({
        ...box,
        height: 40,
        corner: '10px',
      });
      // The 1px edge does not make it taller than its neighbour.
      expect(await shape('Default', 'outline')).toMatchObject({ ...box, height: 40 });
      expect(await shape('Icon-only', 'Add record')).toMatchObject({ width: 40, height: 40 });
      expect(await shape('Compact and icon-only', 'Add item')).toMatchObject({
        height: 32,
        corner: '6px',
      });
      expect(await shape('Compact and icon-only', 'Add')).toMatchObject({ width: 32, height: 32 });
      expect(await shape('Responsive size', 'Add item')).toMatchObject({
        width: responsive,
        height: responsive,
      });

      const heights = await buttons
        .getByRole('button')
        .evaluateAll((nodes) => nodes.map((node) => node.getBoundingClientRect().height));
      expect([...new Set(heights)].sort()).toEqual([32, responsive, 40].sort());
    });
  }

  test('dim when unavailable instead of changing colour', async ({ page }) => {
    const buttons = await open(page, 'Button');
    const primary = buttons.getByRole('button', { name: 'Primary', exact: true });
    const disabled = buttons.getByRole('button', { name: 'Disabled', exact: true });
    await expect(primary).toHaveCSS('opacity', '1');
    await expect(primary).toHaveCSS('cursor', 'pointer');
    await expect(disabled).toHaveCSS('opacity', '0.4');
    await expect(disabled).toHaveCSS('cursor', 'not-allowed');
    for (const property of ['background-color', 'color'])
      await expect(disabled).toHaveCSS(
        property,
        await primary.evaluate(
          (node, name) => getComputedStyle(node).getPropertyValue(name),
          property,
        ),
      );

    const focusable = await open(page, 'PressButton');
    const waiting = focusable.getByRole('button', { name: 'New agent' });
    await expect(waiting).toBeEnabled({ enabled: false });
    await expect(waiting).toHaveCSS('opacity', '0.4');
    await expect(waiting).toHaveCSS('cursor', 'not-allowed');
  });

  test('hold the leading glyph in a 16px box beside the label', async ({ page }) => {
    const buttons = await open(page, 'Button');
    const button = buttons
      .getByRole('figure', { name: 'Compact and icon-only' })
      .getByRole('button', { name: 'Add item', exact: true });
    const slot = parent(button.locator('svg'));
    // Whatever size a glyph draws itself at, the label stays where it is.
    for (const drawn of ['16', '9', '40']) {
      await button.locator('svg').evaluate((node, size) => {
        node.setAttribute('width', size);
        node.setAttribute('height', size);
      }, drawn);
      const box = await slot.boundingBox();
      expect([box?.width, box?.height]).toEqual([16, 16]);
    }
  });

  for (const [preference, settled] of [
    ['no-preference', '0.96'],
    ['reduce', 'none'],
  ] as const) {
    test(`settle to ${settled} when pressed with motion preference ${preference}`, async ({
      page,
    }) => {
      await page.emulateMedia({ reducedMotion: preference });
      const press = async (button: Locator, scale: string) => {
        await button.hover({ force: true });
        await page.mouse.down();
        await expect.poll(() => button.evaluate((node) => node.matches(':active'))).toBe(true);
        // A button that must keep its size keeps it after the time a change would take, too.
        await atRest(button);
        await expect(button).toHaveCSS('scale', scale);
        await page.mouse.up();
        await expect(button).toHaveCSS('scale', 'none');
      };
      const buttons = await open(page, 'Button');
      await press(buttons.getByRole('button', { name: 'Primary', exact: true }), settled);
      // An unavailable control does not answer the hand.
      const focusable = await open(page, 'PressButton');
      await press(focusable.getByRole('button', { name: 'New agent' }), 'none');
    });
  }

  test('keep the quiet variant readable while it waits', async ({ page }) => {
    const buttons = await open(page, 'Button');
    const sample = buttons.getByRole('figure', { name: 'Quiet, ready and waiting' });
    const ready = sample.getByRole('button', { name: 'New agent' });
    const waiting = sample.getByRole('button', { name: 'Checking access' });
    const surface = await painted(page, 'background-color', '--dsw-alias-bg-layer-1');
    const edge = await painted(page, 'border-top-color', '--dsw-alias-border-l2');
    for (const button of [ready, waiting]) {
      await expect(button).toHaveCSS('background-color', surface);
      await expect(button).toHaveCSS('border-top-color', edge);
      await expect(button).toHaveCSS('border-top-width', '1px');
      await expect(button).toHaveCSS('opacity', '1');
    }
    expect(await motions(waiting)).toEqual([{ duration: 800, endless: true }]);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await expect.poll(() => motions(waiting)).toEqual([]);
  });

  test('colour every variant at rest, under the pointer and pressed', async ({ page }) => {
    // The fill and the edge of each state. Without a fill the surface shows through.
    const looks = [
      {
        name: 'Primary',
        label: '--dsw-alias-button-primary-foreground',
        rest: ['--dsw-alias-button-primary-fill'],
        hover: ['--dsw-alias-button-primary-hover'],
        pressed: ['--dsw-alias-button-primary-active'],
      },
      {
        name: 'ghost',
        label: '--dsw-alias-label-primary',
        rest: [null],
        hover: ['--dsw-alias-interactive-bg-hover'],
        pressed: ['--dsw-alias-interactive-bg-active'],
      },
      {
        name: 'outline',
        label: '--dsw-alias-label-primary',
        rest: [null, '--dsw-alias-border-l3'],
        hover: ['--dsw-alias-interactive-bg-hover', '--dsw-alias-border-l4'],
        pressed: ['--dsw-alias-interactive-bg-hover', '--dsw-alias-border-l4'],
      },
      {
        name: 'New agent',
        label: '--dsw-alias-label-primary',
        rest: ['--dsw-alias-bg-layer-1', '--dsw-alias-border-l2'],
        hover: ['--dsw-alias-bg-layer-1', '--dsw-alias-border-l3'],
        pressed: ['--dsw-alias-bg-layer-1', '--dsw-alias-border-l4'],
      },
      {
        name: 'toolbar',
        label: '--dsw-static-zinc-0',
        rest: ['--dsw-alias-button-tool-bar-fill'],
        hover: ['--dsw-alias-button-tool-bar-hover'],
        pressed: ['--dsw-alias-button-tool-bar-hover'],
      },
      {
        name: 'danger',
        label: '--dsw-alias-state-error-primary',
        rest: ['--dsw-alias-interactive-bg-hover-danger', '--dsw-alias-state-error-secondary'],
        hover: ['--dsw-alias-interactive-bg-hover-danger', '--dsw-alias-state-error-primary'],
        pressed: ['--dsw-alias-interactive-bg-hover-danger', '--dsw-alias-state-error-primary'],
      },
    ] as const;
    await page.emulateMedia({ reducedMotion: 'reduce' });
    const buttons = await open(page, 'Button');
    for (const { name, label, rest, hover, pressed } of looks) {
      const button = buttons.getByRole('button', { name, exact: true });
      const expectLook = async ([fill, edge]: readonly (string | null)[]) => {
        await expect(button).toHaveCSS(
          'background-color',
          fill ? await painted(page, 'background-color', fill) : CLEAR,
        );
        await expect(button).toHaveCSS('border-top-width', edge ? '1px' : '0px');
        if (edge)
          await expect(button).toHaveCSS(
            'border-top-color',
            await painted(page, 'border-top-color', edge),
          );
        await expect(button).toHaveCSS('color', await painted(page, 'color', label));
      };
      await expectLook(rest);
      await expectNoShadow(button);
      await button.hover();
      await expectState(button, ':hover');
      await expectLook(hover);
      // Only the primary one lifts, and only the dangerous one gets a second wash of its colour.
      const lift = await painted(page, 'box-shadow', '--dsw-shadow-accent-hover');
      await expect
        .poll(() => shadowOf(button), name)
        .toEqual(name === 'Primary' ? paintedLayers(lift) : []);
      await expect.poll(() => washed(button), name).toBe(name === 'danger');
      await page.mouse.down();
      await expectState(button, ':active');
      await expectLook(pressed);
      await page.mouse.up();
      await page.mouse.move(0, 0);
    }
  });

  test('ignore the pointer when unavailable, and keep a pending label readable', async ({
    page,
  }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    const disabled = (await open(page, 'Button')).getByRole('button', { name: 'Disabled' });
    const fill = await painted(page, 'background-color', '--dsw-alias-button-primary-fill');
    await disabled.hover({ force: true });
    await expectState(disabled, ':hover');
    await expect(disabled).toHaveCSS('background-color', fill);
    await expectNoShadow(disabled);

    const waiting = (await open(page, 'PressButton')).getByRole('button', { name: 'New agent' });
    await waiting.hover({ force: true });
    await expectState(waiting, ':hover');
    await expect(waiting).toHaveCSS('background-color', CLEAR);

    // The mark for a label that says what is going on lifts the dimming.
    await expect(waiting).toHaveCSS('opacity', '0.4');
    await waiting.evaluate((node) => node.setAttribute('data-visible-pending', 'true'));
    await expect(waiting).toHaveCSS('opacity', '1');
  });

  test('set text, padding and gap by size, and grow up to 860px', async ({ page }) => {
    const buttons = await open(page, 'Button', 861);
    const button = (state: string, name: string) =>
      buttons
        .getByRole('figure', { name: state, exact: true })
        .getByRole('button', { name, exact: true });
    for (const [state, name, size, line, padding] of [
      ['Default', 'Primary', '14px', '22px', '14px'],
      ['Compact and icon-only', 'Add item', '12px', '18px', '10px'],
      ['Responsive size', 'Continue', '14px', '22px', '14px'],
      ['Icon-only', 'Add record', '14px', '22px', '0px'],
      ['Compact and icon-only', 'Add', '12px', '18px', '0px'],
      ['Responsive size', 'Add item', '14px', '22px', '0px'],
    ] as const) {
      const control = button(state, name);
      await expect(control).toHaveCSS('font-size', size);
      await expect(control).toHaveCSS('line-height', line);
      await expect(control).toHaveCSS('padding', padding === '0px' ? '0px' : `0px ${padding}`);
      await expect(control).toHaveCSS('column-gap', '4px');
    }
    const height = async () => (await button('Responsive size', 'Continue').boundingBox())!.height;
    await expect.poll(height).toBe(36);
    await page.setViewportSize({ width: 860, height: 900 });
    await expect.poll(height).toBe(44);
  });

  test('show keyboard focus as a ring, or as a line at the responsive size', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    const buttons = await open(page, 'Button');
    const ring = paintedLayers(await painted(page, 'box-shadow', '--focus-ring'));
    expect(ring).not.toEqual([]);
    const accent = await painted(page, 'outline-color', '--dsw-alias-brand-primary');
    const focused = async (state: string, name: string) => {
      const button = buttons
        .getByRole('figure', { name: state, exact: true })
        .getByRole('button', { name, exact: true });
      await button.focus();
      await expect(button.and(page.locator(':focus-visible'))).toBeFocused();
      return button;
    };
    const ringed = [
      ['Default', 'Primary'],
      ['Default', 'danger'],
      ['Compact and icon-only', 'Add item'],
    ] as const;
    for (const [state, name] of ringed) {
      const button = await focused(state, name);
      await expect.poll(() => shadowOf(button), name).toEqual(ring);
      await expect(button).toHaveCSS('outline-style', 'none');
      // The pointer does not take the ring away.
      await button.hover();
      await expectState(button, ':hover');
      await expect.poll(() => shadowOf(button), name).toEqual(ring);
      await page.mouse.move(0, 0);
    }
    const lined = await focused('Responsive size', 'Continue');
    await expectNoShadow(lined);
    await expect(lined).toHaveCSS('outline', `${accent} solid 2px`);
    await expect(lined).toHaveCSS('outline-offset', '2px');

    // Forced colors remove every shadow, so each size needs a line there.
    await page.emulateMedia({ forcedColors: 'active' });
    for (const [state, name] of [['Responsive size', 'Continue'], ...ringed] as const) {
      const button = await focused(state, name);
      await expect(button).toHaveCSS('outline-style', 'solid');
      await expect(button).toHaveCSS('outline-width', '2px');
    }
  });

  test('leave distances and width to the place of use', async ({ page }) => {
    const trigger = (await open(page, 'Picker')).getByRole('button', { name: /^Sort order/ });
    await expect(trigger).toHaveCSS('column-gap', '6px');
    await expect(trigger).toHaveCSS('justify-content', 'space-between');

    // One class is enough to give an icon-only button another width, even if its rule comes first.
    const buttons = await open(page, 'Button');
    await page.evaluate(() => {
      const sheet = document.createElement('style');
      sheet.textContent = '.place-of-use { width: 72px }';
      document.head.prepend(sheet);
    });
    for (const [state, name] of [
      ['Icon-only', 'Add record'],
      ['Compact and icon-only', 'Add'],
      ['Responsive size', 'Add item'],
    ] as const) {
      const button = buttons
        .getByRole('figure', { name: state, exact: true })
        .getByRole('button', { name, exact: true });
      await button.evaluate((node) => node.classList.add('place-of-use'));
      await expect(button).toHaveCSS('width', '72px');
    }
  });
});

test('hover, focus and press ease in, and change at once under reduced motion', async ({
  page,
}) => {
  await open(page, 'Button');
  const milliseconds = async (token: string) =>
    1000 * Number.parseFloat(await painted(page, 'transition-duration', token));
  const usual = await milliseconds('--ds-transition-duration');
  const fast = await milliseconds('--ds-transition-duration-fast');
  expect(usual).toBeGreaterThan(fast);
  expect(fast).toBeGreaterThan(0);

  const controls = [
    ['Button', 'Primary', { background: [usual], 'box-shadow': [fast], scale: [fast] }],
    ['Pill', 'Toggle', { background: [usual], color: [usual], 'box-shadow': [fast] }],
    ['Input', 'Empty input', { border: [usual], 'box-shadow': [fast] }],
  ] as const;
  for (const [example, name, expected] of controls) {
    for (const reducedMotion of ['no-preference', 'reduce'] as const) {
      await page.emulateMedia({ reducedMotion });
      const region = await open(page, example);
      const control = region.getByRole(example === 'Input' ? 'textbox' : 'button', {
        name,
        exact: true,
      });
      // The edge, and with it every change of state, is on the field around the input.
      const drawn = example === 'Input' ? parent(control) : control;
      const changes = await gradualChanges(drawn);
      for (const step of [
        // Focus that follows a key is drawn, as it is for somebody who uses the keyboard.
        () => page.keyboard.press('Tab'),
        () => control.focus(),
        () => control.blur(),
        () => control.hover(),
        () => page.mouse.down(),
        () => page.mouse.up(),
        () => page.mouse.move(0, 0),
      ]) {
        await step();
        await atRest(drawn);
      }
      const seen = expect.poll(() => changes.jsonValue(), `${example}, ${reducedMotion}`);
      if (reducedMotion === 'reduce') await seen.toEqual({});
      else await seen.toMatchObject(expected);
    }
  }
});

test('a text field keeps one border around the glyph and the input', async ({ page }) => {
  const fields = await open(page, 'Input');
  const input = fields.getByRole('textbox', { name: 'Search input' });
  const field = parent(input);
  await expect(field.locator('svg')).toBeVisible();
  await expect(field).toHaveCSS('border-top-width', '1px');
  await expect(field).toHaveCSS('border-top-style', 'solid');
  await expect(field).toHaveCSS('border-top-left-radius', '10px');
  const resting = await painted(page, 'border-top-color', '--dsw-alias-border-l2');
  await expect(field).toHaveCSS('border-top-color', resting);
  await expectNoShadow(field);

  const size = await field.boundingBox();
  await input.focus();
  const accent = await painted(page, 'border-top-color', '--dsw-alias-state-business-primary');
  expect(accent).not.toBe(resting);
  await expect(field).toHaveCSS('border-top-color', accent);
  await expect(field).toHaveCSS(
    'box-shadow',
    await painted(page, 'box-shadow', '--dsw-ring-accent-soft'),
  );
  // Focus never grows the field.
  expect(await field.boundingBox()).toEqual(size);
  await expect(input).toHaveCSS('border-top-width', '0px');
  await expect(input).toHaveCSS('outline-style', 'none');
});

test('the label of a field is a small strong caption, written as it is typed', async ({ page }) => {
  const fields = await open(page, 'Input');
  // Only a class draws this label, so the case has to put one on the page. That the forms of the
  // product use the class is not proved here. Once the label is a component of its own, it gets a
  // sample in the catalogue, and this case goes.
  await fields.getByRole('textbox', { name: 'Empty input' }).evaluate((input) => {
    const label = document.createElement('label');
    label.className = 'field__label';
    label.textContent = 'Project name';
    input.parentElement!.before(label);
  });
  const label = fields.getByText('Project name', { exact: true });
  await expect(label).toHaveCSS('font-size', '12px');
  await expect(label).toHaveCSS('font-weight', '500');
  await expect(label).toHaveCSS('line-height', '18px');
  await expect(label).toHaveCSS('text-transform', 'none');
  await expect(label).toHaveCSS('color', await painted(page, 'color', '--dsw-alias-label-caption'));
  await label.evaluate((node) => node.remove());
});

test('picker rows show hover, focus and selection in different ways', async ({ page }) => {
  const pickers = await open(page, 'Picker');
  await pickers.getByRole('button', { name: /^Sort order/ }).click();
  const list = page.getByRole('listbox');
  const selected = list.getByRole('option', { name: 'Recent', exact: true });
  const other = list.getByRole('option', { name: 'Name', exact: true });
  const unavailable = list.getByRole('option', { name: /Priority/ });
  const hovered = await painted(page, 'background-color', '--dsw-alias-interactive-bg-hover');

  for (const row of [selected, other, unavailable]) {
    await expect(row).toHaveCSS('min-height', '40px');
    await expect(row).toHaveCSS('border-top-left-radius', '7px');
    await expect(row).toHaveCSS('box-sizing', 'border-box');
  }
  // The tick alone says which row is selected; a fill would read as hover.
  await expect(selected).toHaveAttribute('aria-selected', 'true');
  await expect(selected).toHaveCSS('background-color', CLEAR);
  await expect(selected.locator('svg')).toHaveCSS('flex-shrink', '0');
  await expect(other.locator('svg')).toHaveCount(0);

  await other.hover();
  await expect(other).toHaveCSS('background-color', hovered);
  await expect(other).toHaveCSS('cursor', 'pointer');
  await unavailable.hover();
  await expect(unavailable).toHaveCSS('cursor', 'not-allowed');
  await expect(unavailable).toHaveCSS('background-color', CLEAR);

  await page.keyboard.press('ArrowUp');
  const focused = list.locator(':focus-visible');
  await expect(focused).toHaveCSS('box-shadow', await painted(page, 'box-shadow', '--focus-ring'));
});

test('each state of the dot has its colour, and only running moves', async ({ page }) => {
  const colours = {
    done: '--dsw-alias-state-success-primary',
    neutral: '--dsw-alias-label-tertiary',
    warning: '--dsw-alias-state-warn-primary',
    ongoing: '--dsw-alias-state-business-primary',
    error: '--dsw-alias-state-error-primary',
  };
  const dots = await open(page, 'StateDot');
  const dot = (state: string) => dots.locator(`[data-state="${state}"]`);
  for (const [state, token] of Object.entries(colours)) {
    expect(await drawnColour(page, dot(state)), state).toEqual(await drawnToken(page, token));
    expect(await motions(dot(state)), state).toEqual(
      state === 'ongoing' ? [{ duration: 1800, endless: true }] : [],
    );
  }

  // The ring is what moves; without it the labelled core is still there.
  const ring = dot('ongoing').locator('> *');
  await expect(ring).toBeVisible();
  await expect(ring).toHaveCSS(
    'border-top-color',
    await painted(page, 'border-top-color', colours.ongoing),
  );
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await expect(ring).toBeHidden();
  await expect(dot('ongoing')).toBeVisible();
  expect(await motions(dot('ongoing'))).toEqual([]);
});

test('a skeleton sweeps quietly, and lies still under reduced motion', async ({ page }) => {
  const region = await open(page, 'Skeleton');
  const block = region.locator('[aria-hidden="true"]');
  await expect(block).toHaveCSS(
    'background-color',
    await painted(page, 'background-color', '--dsw-alias-bg-skeleton'),
  );
  expect(await motions(block)).toEqual([{ duration: 1600, endless: true }]);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await expect.poll(() => motions(block)).toEqual([]);
});

test('a confirmation fills one answer and only outlines the other', async ({ page }) => {
  const confirmations = await open(page, 'RiskConfirmation');
  const fill = await painted(page, 'background-color', '--dsw-alias-button-primary-fill');
  for (const [opener, filled, outlined] of [
    ['Open confirmation', 'Remove', 'Cancel'],
    ['Emphasize keeping', 'Cancel', 'Remove'],
  ] as const) {
    await confirmations.getByRole('button', { name: opener }).click();
    const dialog = page.getByRole('dialog', { name: 'Remove sample item' });
    await expect(dialog.getByRole('button', { name: filled })).toHaveCSS('background-color', fill);
    const quiet = dialog.getByRole('button', { name: outlined });
    await expect(quiet).toHaveCSS('background-color', CLEAR);
    await expect(quiet).toHaveCSS('border-top-width', '1px');

    const acknowledgement = dialog.getByRole('checkbox');
    await page.keyboard.press('Tab');
    await expect(acknowledgement).toBeFocused();
    await expect(acknowledgement).toHaveCSS(
      'box-shadow',
      await painted(page, 'box-shadow', '--focus-ring'),
    );
    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();
  }
});

test('a dialog stays centred in one card size and scrolls only its content', async ({ page }) => {
  for (const [width, card] of [
    [1440, 700],
    [1000, 600],
  ] as const) {
    const samples = await open(page, 'Modal', width);
    await samples.getByRole('button', { name: 'Open dialog' }).click();
    const dialog = page.getByRole('dialog', { name: 'Example dialog' });
    const title = dialog.getByRole('heading', { name: 'Example dialog' });
    const done = dialog.getByRole('button', { name: 'Done' });
    const content = dialog.getByText('Edit the sample item.');
    await expect(dialog).toHaveCSS('box-sizing', 'border-box');
    const centred = async () => {
      const box = (await dialog.boundingBox())!;
      expect(box.width).toBe(card);
      expect(box.x).toBeCloseTo((width - box.width) / 2, 0);
      expect(box.y).toBeCloseTo((900 - box.height) / 2, 0);
      return box;
    };
    expect((await centred()).height).toBeLessThan(540);

    await content.evaluate((node) => {
      node.style.cssText = 'flex: none; height: 3000px';
    });
    // A fifth of the screen stays free above and below, however long the content is.
    expect((await centred()).height).toBe(540);
    const fixed = await Promise.all([title.boundingBox(), done.boundingBox()]);
    await content.evaluate((node) => node.scrollIntoView({ block: 'end', behavior: 'instant' }));
    expect((await content.boundingBox())!.y).toBeLessThan(0);
    expect(await Promise.all([title.boundingBox(), done.boundingBox()])).toEqual(fixed);
    await expect(title).toBeInViewport({ ratio: 1 });
    await expect(done).toBeInViewport({ ratio: 1 });
  }
});

test('table rows place their actions, notes and empty message', async ({ page }) => {
  const samples = await open(page, 'Table');
  const table = samples.getByRole('table', { name: 'Sample items' });
  // Named for a screen reader, and not drawn above a column of buttons.
  const heading = table.getByRole('columnheader').getByText('Item actions', { exact: true });
  const hidden = (await heading.boundingBox())!;
  expect(Math.max(hidden.width, hidden.height)).toBeLessThanOrEqual(1);
  // A note belongs to the row above it, so no line separates the two.
  const cells = (name: string) => table.getByRole('row').filter({ hasText: name }).locator('td');
  await expect(cells('Edit Review').first()).toHaveCSS('border-top-width', '1px');
  const note = cells('failed validation');
  await expect(note).toHaveCSS('border-top-width', '0px');
  await expect(note).toHaveCSS('padding-top', '0px');

  const empty = samples.getByRole('cell', { name: 'No items yet' });
  await expect(empty).toHaveCSS('text-align', 'center');
  await expect(empty).toHaveCSS(
    'color',
    await painted(page, 'color', '--dsw-alias-label-secondary'),
  );

  const actions = await open(page, 'TableActions', 390);
  const cell = (await actions.getByRole('cell').last().boundingBox())!;
  const review = (await actions.getByRole('button', { name: 'Review' }).boundingBox())!;
  const publish = (await actions.getByRole('button', { name: 'Publish' }).boundingBox())!;
  // One line even on a phone: the table scrolls before its commands stack.
  expectNear(publish.y, review.y);
  expectNear(publish.x, review.x + review.width + 8);
  expect(publish.x + publish.width).toBeCloseTo(cell.x + cell.width - 16, 0);
});

test('a stacked row puts its actions under the text, an inline row beside it', async ({ page }) => {
  const rows = await open(page, 'ListRow');
  const box = async (element: Locator) => (await element.boundingBox())!;
  const stacked = await box(rows.getByText('Its actions sit underneath.'));
  const under = await box(rows.getByRole('button', { name: 'Choose version' }));
  expect(under.y).toBeGreaterThanOrEqual(stacked.y + stacked.height);
  expectNear(under.x, stacked.x);

  const inline = await box(rows.getByRole('link', { name: /^A longer task title/ }));
  const beside = await box(rows.getByRole('button', { name: 'Details' }));
  expect(beside.x).toBeGreaterThanOrEqual(inline.x + inline.width);
  expect(beside.y + beside.height / 2).toBeCloseTo(inline.y + inline.height / 2, 0);
});
