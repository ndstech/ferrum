import { beforeEach, describe, expect, it, vi } from 'vitest';

const grants: string[] = [];
const revoked: string[] = [];
vi.mock('../ipc/media', () => ({
  newMediaScope: (p: string) => `${p}:${grants.length}`,
  mediaGrantOne: vi.fn(async (path: string, scope: string) => {
    grants.push(scope);
    return path.endsWith('bad.mp3') ? null : `media://${scope}/${path}`;
  }),
  mediaRevoke: vi.fn(async (scope: string) => {
    revoked.push(scope);
  }),
}));
const openExternal = vi.fn();
vi.mock('./shellStore.svelte', () => ({
  shell: { openFileExternal: (p: string) => openExternal(p) },
}));

import { AudioPlayerStore, audioPlayer } from './audioPlayerStore.svelte';
import { toast } from './toastStore.svelte';

class FakeAudio extends EventTarget {
  src = '';
  paused = true;
  volume = 1;
  muted = false;
  currentTime = 0;
  duration = NaN;
  preload = '';
  getAttribute(n: string) {
    return n === 'src' && this.src ? this.src : null;
  }
  removeAttribute() {
    this.src = '';
  }
  load() {}
  pause() {
    this.paused = true;
    this.dispatchEvent(new Event('pause'));
  }
  async play() {
    this.paused = false;
    this.dispatchEvent(new Event('play'));
  }
  fire(n: string) {
    this.dispatchEvent(new Event(n));
  }
}

let fake: FakeAudio;
const entries = ['a.mp3', 'b.flac', 'c.txt', 'd.ogg'].map((name) => ({
  name,
  path: `C:\\m\\${name}`,
  isDir: false,
}));
const tick = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  grants.length = 0;
  revoked.length = 0;
  openExternal.mockClear();
  toast.show('', 0);
  fake = new FakeAudio();
  AudioPlayerStore.useAudioFactory(() => fake as unknown as HTMLAudioElement);
  audioPlayer.reset();
});

describe('audioPlayer store', () => {
  it('plays the clicked file with the folder audio as the list', async () => {
    expect(audioPlayer.play(0, entries, 'C:\\m\\b.flac')).toBe(true);
    await tick();
    expect(audioPlayer.tracks.map((t) => t.name)).toEqual(['a.mp3', 'b.flac', 'd.ogg']);
    expect(audioPlayer.index).toBe(1);
    expect(audioPlayer.active).toBe(true);
    expect(fake.src).toContain('b.flac');
    expect(audioPlayer.playing).toBe(true);
  });

  it('ignores a file that is not in the list', () => {
    expect(audioPlayer.play(0, entries, 'C:\\m\\c.txt')).toBe(false);
    expect(audioPlayer.active).toBe(false);
  });

  it('auto-advances, stops after the last track, and loops when asked', async () => {
    audioPlayer.play(0, entries, 'C:\\m\\b.flac');
    await tick();
    fake.fire('ended');
    await tick();
    expect(audioPlayer.index).toBe(2);
    fake.fire('ended');
    await tick();
    expect(audioPlayer.index).toBe(2);
    expect(audioPlayer.playing).toBe(false);
    expect(audioPlayer.active).toBe(true);
    audioPlayer.toggleLoop();
    audioPlayer.toggle();
    fake.fire('ended');
    await tick();
    expect(audioPlayer.index).toBe(0);
  });

  it('keeps one live grant: the old track scope is revoked when the next loads, all on stop', async () => {
    audioPlayer.play(0, entries, 'C:\\m\\a.mp3');
    await tick();
    const first = grants[0];
    audioPlayer.next();
    await tick();
    expect(revoked).toContain(first);
    const second = grants[1];
    expect(revoked).not.toContain(second);
    audioPlayer.stop();
    expect(revoked).toContain(second);
    expect(audioPlayer.active).toBe(false);
    expect(fake.src).toBe('');
  });

  it('Previous restarts a track that is past 3 s', async () => {
    audioPlayer.play(0, entries, 'C:\\m\\b.flac');
    await tick();
    fake.fire('loadedmetadata');
    audioPlayer.time = 10;
    audioPlayer.previous();
    expect(audioPlayer.index).toBe(1);
    expect(fake.currentTime).toBe(0);
    audioPlayer.time = 1;
    audioPlayer.previous();
    expect(audioPlayer.index).toBe(0);
  });

  it('clamps volume, un-mutes on raise, and seeks inside the track', async () => {
    audioPlayer.play(0, entries, 'C:\\m\\a.mp3');
    await tick();
    audioPlayer.setVolume(2);
    expect(fake.volume).toBe(1);
    audioPlayer.toggleMute();
    expect(fake.muted).toBe(true);
    audioPlayer.volumeBy(-0.05);
    expect(audioPlayer.volume).toBe(0);
    audioPlayer.setVolume(0.5);
    expect(audioPlayer.muted).toBe(false);
    fake.duration = 100;
    fake.fire('durationchange');
    fake.fire('loadedmetadata');
    audioPlayer.seekBy(500);
    expect(fake.currentTime).toBe(100);
    audioPlayer.seekBy(-500);
    expect(fake.currentTime).toBe(0);
  });

  it('a lapsed grant (error after the file had loaded) is re-granted once and resumes', async () => {
    audioPlayer.play(0, entries, 'C:\\m\\a.mp3');
    await tick();
    fake.fire('loadedmetadata');
    audioPlayer.time = 42;
    fake.fire('error');
    await tick();
    expect(grants.length).toBe(2);
    expect(openExternal).not.toHaveBeenCalled();
    expect(audioPlayer.active).toBe(true);
    // The same failure again, without a successful load in between: give up.
    fake.fire('error');
    await tick();
    expect(openExternal).toHaveBeenCalledWith('C:\\m\\a.mp3');
    expect(audioPlayer.active).toBe(false);
  });

  it('a file that cannot be decoded toasts and falls back to the OS app', async () => {
    audioPlayer.play(0, entries, 'C:\\m\\a.mp3');
    await tick();
    fake.fire('error');
    await tick();
    expect(toast.message).toContain('a.mp3');
    expect(openExternal).toHaveBeenCalledWith('C:\\m\\a.mp3');
    expect(audioPlayer.active).toBe(false);
  });

  it('a refused grant falls back too', async () => {
    const list = [{ name: 'bad.mp3', path: 'C:\\m\\bad.mp3', isDir: false }];
    audioPlayer.play(0, list, 'C:\\m\\bad.mp3');
    await tick();
    expect(openExternal).toHaveBeenCalledWith('C:\\m\\bad.mp3');
    expect(audioPlayer.active).toBe(false);
  });
});
