import { act, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { pixelBrand } from '../assets/brand/pixel/identity';
import { landingMascotAssets } from '../assets/brand/pixel/landing/assets';
import { LandingCharacter } from './LandingCharacter';
import { SignInLanding } from './SignInLanding';
import { setAppearance } from '../theme/appearance';

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  setAppearance('light');
  localStorage.removeItem('cma:appearance');
  document.body.removeAttribute('data-ds-dark-theme');
});

describe('the signed-out landing', () => {
  it('says what CMA is and offers one visible primary action', () => {
    render(<SignInLanding onSignIn={vi.fn()} />);
    expect(screen.getByRole('heading', { level: 1, name: 'Cloud Agents' })).toBeInTheDocument();
    expect(screen.getByText('An Agent with its own computer')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Get Started' })).toBeEnabled();
    expect(screen.getByText('Sign in with NyxID to open Agent Manager.')).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'See how it works' })).toHaveAttribute('href', '#how');
  });

  it('links the published terms beside the way in, and only when they exist', () => {
    const { rerender } = render(<SignInLanding onSignIn={vi.fn()} />);
    expect(screen.queryByRole('link', { name: 'Terms of Service' })).toBeNull();
    rerender(
      <SignInLanding
        onSignIn={vi.fn()}
        legalTerms={{
          version: '2026-11-30',
          termsUrl: 'https://legal.example.test/terms',
          privacyUrl: 'https://legal.example.test/privacy',
        }}
      />,
    );
    expect(screen.getByText(/By continuing, you agree to the/)).toBeInTheDocument();
    for (const [name, href] of [
      ['Terms of Service', 'https://legal.example.test/terms'],
      ['Privacy Notice', 'https://legal.example.test/privacy'],
    ]) {
      const links = screen.getAllByRole('link', { name });
      expect(links).toHaveLength(2);
      for (const link of links) {
        expect(link).toHaveAttribute('href', href);
        expect(link).toHaveAttribute('target', '_blank');
        expect(link).toHaveAttribute('rel', 'noopener noreferrer');
      }
    }
  });

  it('never names the agent provider in its branding', () => {
    const { container } = render(<SignInLanding onSignIn={vi.fn()} />);
    expect(container.textContent).not.toMatch(/codex/i);
  });

  it('explains how it works in three ordered steps', () => {
    render(<SignInLanding onSignIn={vi.fn()} />);
    const how = screen.getByRole('region', { name: 'How it works' });
    const steps = [...how.querySelectorAll('ol > li')];
    expect(steps).toHaveLength(3);
    for (const [index, action] of (['idea', 'working', 'love'] as const).entries()) {
      expect(steps[index]?.querySelector('img')).toHaveAttribute(
        'src',
        landingMascotAssets[action].light.poster,
      );
      expect(steps[index]?.querySelector('img')).toHaveAttribute('alt', '');
    }
  });

  it('targets the how-it-works heading without adding a tab stop', () => {
    render(<SignInLanding onSignIn={vi.fn()} />);
    const link = screen.getByRole('link', { name: 'See how it works' });
    const heading = screen.getByRole('heading', {
      level: 2,
      name: 'How it works',
    });
    expect(link).toHaveAttribute('href', `#${heading.id}`);
    expect(heading).toHaveAttribute('tabindex', '-1');
  });

  const appearances = [
    ['light', false],
    ['dark', false],
    ['light', true],
    ['dark', true],
  ] as const;

  describe.each([true, false])('with WebGL support %s', (webgl) => {
    it.each(appearances)('uses the %s ready poster with reduced motion %s', (theme, reduced) => {
      vi.stubGlobal('WebGL2RenderingContext', webgl ? class {} : undefined);
      vi.stubGlobal('matchMedia', () => ({
        matches: reduced,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      }));
      setAppearance(theme);
      const { container } = render(<SignInLanding onSignIn={vi.fn()} />);
      expect(screen.getByRole('img', { name: 'CMA' })).toHaveAttribute(
        'src',
        pixelBrand.landingLockup[theme],
      );
      const hero = container.querySelector('.sign-in-landing__brand');
      expect(hero?.querySelector('img')).toHaveAttribute(
        'src',
        landingMascotAssets.ready[theme].poster,
      );
      expect(hero?.querySelector('canvas, button, .agent-mascot__sprite')).toBeNull();
      expect(screen.getByRole('button', { name: 'Get Started' })).toBeEnabled();
    });
  });

  it('keeps sign-in available when the ready poster cannot load', () => {
    const { container } = render(<SignInLanding onSignIn={vi.fn()} />);
    const hero = container.querySelector('.sign-in-landing__brand');
    const poster = hero?.querySelector('img');
    expect(poster).toHaveAttribute('src', landingMascotAssets.ready.light.poster);
    if (poster) fireEvent.error(poster);
    expect(hero?.querySelector('.agent-mascot__fallback')).toBeInTheDocument();
    expect(hero?.querySelector('canvas')).toBeNull();
    expect(screen.getByRole('button', { name: 'Get Started' })).toBeEnabled();
  });

  it('does not add invitations or activation to signed-in characters', () => {
    vi.useFakeTimers();
    render(<LandingCharacter autoRotate />);
    const character = screen.getByRole('button', { name: 'Spin CMA character' });
    fireEvent.pointerEnter(character);
    fireEvent.focus(character);
    act(() => vi.advanceTimersByTime(5_000));
    expect(character).not.toHaveAttribute('data-invitation');
    expect(character).not.toHaveAttribute('data-activation');
    expect(screen.queryByText('Click to start...')).not.toBeInTheDocument();
  });

  it('announces sign-in once while keeping the destination in view', async () => {
    vi.useFakeTimers();
    const signIn = vi.fn().mockResolvedValue(undefined);
    render(<SignInLanding onSignIn={signIn} />);
    const start = screen.getByRole('button', { name: 'Get Started' });
    start.focus();
    fireEvent.click(start);
    fireEvent.click(start);
    expect(start).toHaveFocus();
    expect(start).toHaveAttribute('aria-disabled', 'true');
    expect(screen.getByRole('status')).toHaveTextContent('Opening NyxID sign-in…');
    expect(screen.getByText('Sign in with NyxID to open Agent Manager.')).toBeVisible();
    await act(() => vi.advanceTimersByTimeAsync(200));
    expect(signIn).toHaveBeenCalledTimes(1);
    expect(signIn).toHaveBeenCalledWith();
  });

  it('restores a usable retry when sign-in fails', async () => {
    vi.useFakeTimers();
    const signIn = vi
      .fn()
      .mockRejectedValueOnce(new Error('Unavailable'))
      .mockResolvedValue(undefined);
    render(<SignInLanding onSignIn={signIn} />);
    fireEvent.click(screen.getByRole('button', { name: 'Get Started' }));
    await act(() => vi.advanceTimersByTimeAsync(200));
    expect(screen.getByRole('alert')).toHaveTextContent('Sign-in could not be started.');
    expect(screen.getByRole('button', { name: 'Get Started' })).toBeEnabled();
    fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    await act(() => vi.advanceTimersByTimeAsync(200));
    expect(signIn).toHaveBeenCalledTimes(2);
  });
});
