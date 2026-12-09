/**
 * Cloudflare Turnstile, loaded only when a visitor opens the chat, so pages make no
 * third-party requests until then. The CSP allows scripts and frames from this origin
 * and no other third party.
 */

export const TURNSTILE_SCRIPT =
  'https://challenges.cloudflare.com/turnstile/v0/api.js?render=explicit';

export interface TurnstileOptions {
  sitekey: string;
  action?: string;
  theme?: 'auto' | 'light' | 'dark';
  size?: 'normal' | 'flexible' | 'compact';
  appearance?: 'always' | 'execute' | 'interaction-only';
  callback?: (token: string) => void;
  'error-callback'?: (code: string) => boolean | void;
  'expired-callback'?: () => void;
  'timeout-callback'?: () => void;
}

export interface TurnstileApi {
  render(container: HTMLElement, options: TurnstileOptions): string | undefined;
  reset(widgetId?: string): void;
  remove(widgetId?: string): void;
}

declare global {
  interface Window {
    turnstile?: TurnstileApi;
  }
}

let loading: Promise<TurnstileApi> | null = null;

export function loadTurnstile(timeoutMs = 15_000): Promise<TurnstileApi> {
  if (window.turnstile) return Promise.resolve(window.turnstile);
  loading ??= new Promise<TurnstileApi>((resolve, reject) => {
    const script = document.createElement('script');
    script.src = TURNSTILE_SCRIPT;
    script.async = true;
    script.referrerPolicy = 'strict-origin-when-cross-origin';
    const timer = setTimeout(() => fail(new Error('the human check took too long to load')), timeoutMs);
    const fail = (error: Error) => {
      clearTimeout(timer);
      script.remove();
      loading = null;
      reject(error);
    };
    script.addEventListener('load', () => {
      clearTimeout(timer);
      if (window.turnstile) resolve(window.turnstile);
      else fail(new Error('the human check did not start'));
    });
    script.addEventListener('error', () => fail(new Error('the human check could not load')));
    document.head.append(script);
  });
  return loading;
}
