import { expect, type Locator } from '@playwright/test';

export async function expectFieldError(field: Locator, message: string, description = message) {
  await expect(field).toHaveAttribute('aria-invalid', 'true');
  await expect(field).toHaveAccessibleDescription(description);
  await expect
    .poll(() =>
      field.evaluate((control: HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement) => {
        const error = control.ownerDocument.getElementById(`${control.id}-error`);
        return {
          linked: control
            .getAttribute('aria-describedby')
            ?.split(/\s+/)
            .includes(error?.id ?? ''),
          visible: Boolean(error?.getClientRects().length),
          invalid: !control.validity.valid,
          message: error?.textContent,
        };
      }),
    )
    .toEqual({ linked: true, visible: true, invalid: true, message });
}

export async function expectFieldErrorCleared(field: Locator) {
  await expect(field).not.toHaveAttribute('aria-invalid');
  await expect(field).toHaveJSProperty('validationMessage', '');
  await expect
    .poll(() =>
      field.evaluate((control) => {
        const id = `${control.id}-error`;
        const describedBy = control.getAttribute('aria-describedby')?.split(/\s+/) ?? [];
        const error = control.ownerDocument.getElementById(id);
        return (
          describedBy.includes(id) || (!!error && error.getAttribute('aria-hidden') !== 'true')
        );
      }),
    )
    .toBe(false);
}
