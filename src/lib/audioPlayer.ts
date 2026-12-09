/**
 * Pure logic of the built-in audio player (no DOM, no stores): which files play in-app, the track
 * list, next / previous / auto-advance, and the player-bar key map. The state lives in
 * `stores/audioPlayerStore.svelte.ts`.
 */
import { isPlainLocalPath } from './stores/imageViewerStore.svelte';

/**
 * Audio the webview (WebView2 / Chromium) can decode natively. The single place to extend. Other
 * audio (wma, ape, ...) is not listed: it keeps opening in the OS default app. The backend serves
 * the same set through `ferrum-media` (`served_mime` in media_protocol.rs).
 */
const PLAYABLE = /\.(mp3|m4a|aac|wav|ogg|oga|opus|flac|weba)$/i;

export function isPlayableAudio(name: string): boolean {
  return PLAYABLE.test(name);
}

/** Enter / double-click may play this entry in-app: playable audio on a plain local disk path. */
export function canPlayInApp(name: string, path: string): boolean {
  return isPlayableAudio(name) && isPlainLocalPath(path);
}

export interface Track {
  path: string;
  name: string;
}

/** Audio files of a pane listing, in listing order; `at` is the index of `path` (-1 = absent). */
export function buildTracks(
  entries: readonly { name: string; path: string; isDir: boolean }[],
  path: string,
): { tracks: Track[]; at: number } {
  const tracks = entries
    .filter((e) => !e.isDir && isPlayableAudio(e.name))
    .map((e) => ({ path: e.path, name: e.name }));
  return { tracks, at: tracks.findIndex((t) => t.path === path) };
}

/** Index to play when track `index` ends: the next one, or -1 = stop (wraps only with `loop`). */
export function nextAfterEnd(index: number, length: number, loop: boolean): number {
  if (length <= 0) return -1;
  if (index + 1 < length) return index + 1;
  return loop ? 0 : -1;
}

/** Index for the Next button/command; -1 = nothing to do (at the end without loop). */
export function nextIndex(index: number, length: number, loop: boolean): number {
  return nextAfterEnd(index, length, loop);
}

/** After this many seconds, "Previous" restarts the track instead of going back one. */
export const RESTART_AFTER = 3;

/** Previous: restart when already past RESTART_AFTER; else the previous track (-1 at the start). */
export function previousIndex(
  index: number,
  length: number,
  loop: boolean,
  elapsed: number,
): number | 'restart' {
  if (elapsed > RESTART_AFTER) return 'restart';
  if (index > 0) return index - 1;
  if (loop && length > 1) return length - 1;
  return 'restart';
}

export const SEEK_STEP = 5;
export const VOLUME_STEP = 0.05;

export function clamp(n: number, lo: number, hi: number): number {
  return Math.min(hi, Math.max(lo, n));
}

export function clampVolume(v: number): number {
  return Number.isFinite(v) ? Math.round(clamp(v, 0, 1) * 100) / 100 : 1;
}

/** Seek target in seconds, kept inside the track (an unknown duration only clamps the start). */
export function seekTarget(current: number, delta: number, duration: number): number {
  const hi = Number.isFinite(duration) && duration > 0 ? duration : Infinity;
  return clamp(current + delta, 0, hi);
}

/** `m:ss` or `h:mm:ss`; `--:--` for an unknown time. */
export function formatTime(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) return '--:--';
  const s = Math.floor(seconds);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = String(s % 60).padStart(2, '0');
  return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${sec}` : `${m}:${sec}`;
}

export type PlayerKey =
  | 'toggle'
  | 'seekBack'
  | 'seekForward'
  | 'volumeUp'
  | 'volumeDown'
  | 'mute'
  | 'next'
  | 'previous'
  | 'leave';

/**
 * Keys while the player bar itself has focus (plain keys only; Ctrl/Alt/Meta chords are left to
 * the command registry). Space toggles here without being a global key: panes use it to mark.
 */
export function playerBarKey(e: {
  key: string;
  ctrlKey?: boolean;
  metaKey?: boolean;
  altKey?: boolean;
}): PlayerKey | undefined {
  if (e.ctrlKey || e.metaKey || e.altKey) return undefined;
  switch (e.key) {
    case ' ':
      return 'toggle';
    case 'ArrowLeft':
      return 'seekBack';
    case 'ArrowRight':
      return 'seekForward';
    case 'ArrowUp':
      return 'volumeUp';
    case 'ArrowDown':
      return 'volumeDown';
    case 'm':
    case 'M':
      return 'mute';
    case 'n':
    case 'N':
    case 'PageDown':
      return 'next';
    case 'p':
    case 'P':
    case 'PageUp':
      return 'previous';
    case 'Escape':
      return 'leave';
    default:
      return undefined;
  }
}
