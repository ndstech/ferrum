/**
 * FER-610: small multi-language layer. `en.ts` is the source of truth and defines the keys;
 * every other catalog is typed against it. `t()` reads a rune, so a component that calls it in
 * its markup (or in a `$derived`) re-renders when the language changes. Messages are plain
 * text: values are inserted as they are and must never be rendered as HTML.
 */
import { en, type Catalog, type Message, type MessageKey } from './en';
import { id } from './id';

export type { Catalog, Message, MessageKey };

export type Locale = 'en' | 'id';

export const LOCALES: readonly Locale[] = ['en', 'id'];

/** Each language under its own name (never translated). */
export const LOCALE_NAMES: Record<Locale, string> = { en: 'English', id: 'Bahasa Indonesia' };

export const catalogs: Record<Locale, Catalog> = { en, id };

let locale = $state<Locale>('en');
/** Set only inside `withLocale` (synchronous lookups in another language). */
let override: Locale | null = null;

export function normalizeLocale(value: unknown): Locale {
  return value === 'id' ? 'id' : 'en';
}

export function getLocale(): Locale {
  return locale;
}

export function setLocale(value: unknown): void {
  locale = normalizeLocale(value);
  if (typeof document !== 'undefined') document.documentElement.lang = locale;
}

/** Run `fn` with another language, e.g. to search a label in both. */
export function withLocale<T>(value: Locale, fn: () => T): T {
  const previous = override;
  override = value;
  try {
    return fn();
  } finally {
    override = previous;
  }
}

export type Params = Record<string, string | number>;

export function t(key: MessageKey, params?: Params): string {
  const current = locale; // read first: this is the reactive dependency
  const message: Message = catalogs[override ?? current][key] ?? en[key] ?? key;
  const text =
    typeof message === 'string' ? message : params?.count === 1 ? message.one : message.other;
  if (!params) return text;
  return text.replace(/\{(\w+)\}/g, (whole, name: string) =>
    Object.hasOwn(params, name) ? String(params[name]) : whole,
  );
}
