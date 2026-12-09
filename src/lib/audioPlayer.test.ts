import { describe, expect, it } from 'vitest';
import {
  buildTracks,
  canPlayInApp,
  clampVolume,
  formatTime,
  isPlayableAudio,
  nextAfterEnd,
  nextIndex,
  playerBarKey,
  previousIndex,
  seekTarget,
} from './audioPlayer';

describe('format gating', () => {
  it('plays what the webview decodes natively, any case', () => {
    for (const n of [
      'a.mp3',
      'A.M4A',
      'a.aac',
      'a.wav',
      'a.ogg',
      'a.oga',
      'a.opus',
      'a.flac',
      'a.weba',
    ]) {
      expect(isPlayableAudio(n), n).toBe(true);
    }
  });
  it('leaves everything else to the OS', () => {
    for (const n of ['a.wma', 'a.ape', 'a.mka', 'a.mp4', 'a.txt', 'mp3', 'a.mp3.bak']) {
      expect(isPlayableAudio(n), n).toBe(false);
    }
  });
  it('needs a plain local disk path (not archive, URI, device, bare name)', () => {
    expect(canPlayInApp('a.mp3', 'C:\\m\\a.mp3')).toBe(true);
    expect(canPlayInApp('a.mp3', '\\\\nas\\share\\a.mp3')).toBe(true);
    expect(canPlayInApp('a.mp3', 'C:\\m\\x.zip\\a.mp3')).toBe(false);
    expect(canPlayInApp('a.mp3', 'ftp://h/a.mp3')).toBe(false);
    expect(canPlayInApp('a.mp3', 'recent://a.mp3')).toBe(false);
    expect(canPlayInApp('a.mp3', '\\\\?\\C:\\a.mp3')).toBe(false);
    expect(canPlayInApp('a.wma', 'C:\\m\\a.wma')).toBe(false);
  });
});

describe('track list', () => {
  const e = (name: string, isDir = false) => ({ name, path: `C:\\m\\${name}`, isDir });
  it('keeps the audio files in listing order and finds the start', () => {
    const entries = [
      e('z.mp3'),
      e('sub', true),
      e('cover.jpg'),
      e('a.flac'),
      e('b.wma'),
      e('m.ogg'),
    ];
    const { tracks, at } = buildTracks(entries, 'C:\\m\\a.flac');
    expect(tracks.map((t) => t.name)).toEqual(['z.mp3', 'a.flac', 'm.ogg']);
    expect(at).toBe(1);
  });
  it('reports a missing start as -1; a folder named like audio is skipped', () => {
    expect(buildTracks([e('x.mp3', true)], 'C:\\m\\x.mp3')).toEqual({ tracks: [], at: -1 });
  });
});

describe('next / previous / auto-advance', () => {
  it('advances and stops at the end', () => {
    expect(nextAfterEnd(0, 3, false)).toBe(1);
    expect(nextAfterEnd(2, 3, false)).toBe(-1);
    expect(nextAfterEnd(0, 0, false)).toBe(-1);
  });
  it('wraps with loop (a single track repeats)', () => {
    expect(nextAfterEnd(2, 3, true)).toBe(0);
    expect(nextAfterEnd(0, 1, true)).toBe(0);
  });
  it('Next does nothing past the last track unless looping', () => {
    expect(nextIndex(2, 3, false)).toBe(-1);
    expect(nextIndex(2, 3, true)).toBe(0);
  });
  it('Previous restarts after 3 s, else goes back, else restarts at the start', () => {
    expect(previousIndex(2, 3, false, 10)).toBe('restart');
    expect(previousIndex(2, 3, false, 1)).toBe(1);
    expect(previousIndex(0, 3, false, 1)).toBe('restart');
    expect(previousIndex(0, 3, true, 1)).toBe(2);
    expect(previousIndex(0, 1, true, 1)).toBe('restart');
  });
});

describe('numbers', () => {
  it('formats time', () => {
    expect(formatTime(0)).toBe('0:00');
    expect(formatTime(65.9)).toBe('1:05');
    expect(formatTime(3725)).toBe('1:02:05');
    expect(formatTime(NaN)).toBe('--:--');
    expect(formatTime(-1)).toBe('--:--');
  });
  it('clamps volume and seek', () => {
    expect(clampVolume(1.4)).toBe(1);
    expect(clampVolume(-1)).toBe(0);
    expect(clampVolume(0.1 + 0.2)).toBe(0.3);
    expect(clampVolume(NaN)).toBe(1);
    expect(seekTarget(3, -5, 100)).toBe(0);
    expect(seekTarget(98, 5, 100)).toBe(100);
    expect(seekTarget(10, 5, 0)).toBe(15);
  });
});

describe('player bar keys', () => {
  it('maps plain keys', () => {
    expect(playerBarKey({ key: ' ' })).toBe('toggle');
    expect(playerBarKey({ key: 'ArrowLeft' })).toBe('seekBack');
    expect(playerBarKey({ key: 'ArrowRight' })).toBe('seekForward');
    expect(playerBarKey({ key: 'ArrowUp' })).toBe('volumeUp');
    expect(playerBarKey({ key: 'ArrowDown' })).toBe('volumeDown');
    expect(playerBarKey({ key: 'M' })).toBe('mute');
    expect(playerBarKey({ key: 'Escape' })).toBe('leave');
    expect(playerBarKey({ key: 'x' })).toBeUndefined();
  });
  it('leaves chords to the command registry', () => {
    expect(playerBarKey({ key: ' ', ctrlKey: true })).toBeUndefined();
    expect(playerBarKey({ key: 'ArrowLeft', altKey: true })).toBeUndefined();
  });
});
