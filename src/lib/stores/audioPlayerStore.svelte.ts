/**
 * State of the built-in audio player: a docked, non-modal bar, so the music keeps playing while
 * the panes browse elsewhere. One detached HTMLAudioElement (never in the DOM) plays the file
 * through the `ferrum-media` protocol. The grant of the playing file lives under the player's OWN
 * scope, so a pane navigation revoking its thumbnail scopes never cuts the stream; the scope is
 * revoked when the player moves to another track or stops.
 */
import { getPane, type PaneEntryInfo } from './panesRegistry.svelte';
import type { PaneId } from '../uiState.svelte';
import { mediaGrantOne, mediaRevoke, newMediaScope } from '../ipc/media';
import { toast } from './toastStore.svelte';
import { shell } from './shellStore.svelte';
import {
  SEEK_STEP,
  VOLUME_STEP,
  buildTracks,
  clampVolume,
  nextAfterEnd,
  nextIndex,
  previousIndex,
  seekTarget,
  type Track,
} from '../audioPlayer';

type Entry = Pick<PaneEntryInfo, 'name' | 'path' | 'isDir'>;

let makeAudio = (): HTMLAudioElement => new Audio();

class AudioPlayerStore {
  /** The bar is shown (a track list is loaded). */
  active = $state(false);
  pane = $state<PaneId>(0);
  tracks = $state<Track[]>([]);
  index = $state(0);
  playing = $state(false);
  /** Seconds played / total (0 until the metadata is known). */
  time = $state(0);
  duration = $state(0);
  volume = $state(1);
  muted = $state(false);
  /** Loop the whole track list (off: stop after the last track). */
  loop = $state(false);

  #audio: HTMLAudioElement | null = null;
  #scope: string | null = null;
  #seq = 0;
  #loaded = false;
  #retried = false;
  #pendingSeek = 0;

  get track(): Track | undefined {
    return this.tracks[this.index];
  }

  get hasNext(): boolean {
    return nextIndex(this.index, this.tracks.length, this.loop) >= 0;
  }

  /** Start playing `path`; the track list is the playable files of `entries` in listing order. */
  play(pane: PaneId, entries: readonly Entry[], path: string): boolean {
    const { tracks, at } = buildTracks(entries, path);
    if (at < 0) return false;
    this.pane = pane;
    this.tracks = tracks;
    this.index = at;
    this.active = true;
    void this.#load(0);
    return true;
  }

  toggle(): void {
    const a = this.#audio;
    if (!this.active || !a) return;
    if (a.paused) void this.#start();
    else a.pause();
  }

  next(): void {
    const i = nextIndex(this.index, this.tracks.length, this.loop);
    if (i >= 0) this.#goto(i);
  }

  previous(): void {
    const r = previousIndex(this.index, this.tracks.length, this.loop, this.time);
    if (r === 'restart') this.seekTo(0);
    else this.#goto(r);
  }

  seekTo(seconds: number): void {
    const a = this.#audio;
    if (!a || !this.active) return;
    const t = seekTarget(seconds, 0, this.duration);
    if (this.#loaded) a.currentTime = t;
    else this.#pendingSeek = t;
    this.time = t;
  }

  seekBy(delta: number = SEEK_STEP): void {
    this.seekTo(seekTarget(this.time, delta, this.duration));
  }

  setVolume(v: number): void {
    this.volume = clampVolume(v);
    if (this.volume > 0) this.muted = false;
    this.#applyVolume();
  }

  volumeBy(delta: number = VOLUME_STEP): void {
    this.setVolume((this.muted ? 0 : this.volume) + delta);
  }

  toggleMute(): void {
    this.muted = !this.muted;
    this.#applyVolume();
  }

  toggleLoop(): void {
    this.loop = !this.loop;
  }

  /** Stop, release the media grant and hide the bar. */
  stop(): void {
    this.#seq++;
    const a = this.#audio;
    if (a) {
      a.pause();
      a.removeAttribute('src');
      a.load();
    }
    this.#revokeScope();
    this.active = false;
    this.playing = false;
    this.tracks = [];
    this.index = 0;
    this.time = 0;
    this.duration = 0;
  }

  /** Put keyboard focus back on the pane the list came from. */
  focusPane(): void {
    getPane(this.pane)?.focusList?.();
  }

  /** Test hook: swap the audio element factory (jsdom cannot play). */
  static useAudioFactory(f: () => HTMLAudioElement): void {
    makeAudio = f;
  }

  /** Test hook. */
  reset(): void {
    this.stop();
    this.#audio = null;
    this.volume = 1;
    this.muted = false;
    this.loop = false;
  }

  #goto(i: number): void {
    this.index = i;
    void this.#load(0);
  }

  #applyVolume(): void {
    if (!this.#audio) return;
    this.#audio.volume = this.volume;
    this.#audio.muted = this.muted;
  }

  #revokeScope(): void {
    if (this.#scope) void mediaRevoke(this.#scope);
    this.#scope = null;
  }

  async #start(): Promise<void> {
    try {
      await this.#audio?.play();
    } catch (e) {
      // A new load interrupting play() is normal; anything else surfaces through 'error'.
      if ((e as { name?: string })?.name === 'NotAllowedError') this.playing = false;
    }
  }

  #element(): HTMLAudioElement {
    if (this.#audio) return this.#audio;
    const a = makeAudio();
    a.preload = 'auto';
    a.addEventListener('timeupdate', () => (this.time = a.currentTime));
    a.addEventListener('durationchange', () => {
      this.duration = Number.isFinite(a.duration) ? a.duration : 0;
    });
    a.addEventListener('loadedmetadata', () => {
      this.#loaded = true;
      if (this.#pendingSeek > 0) {
        a.currentTime = this.#pendingSeek;
        this.#pendingSeek = 0;
      }
    });
    a.addEventListener('play', () => (this.playing = true));
    a.addEventListener('pause', () => (this.playing = false));
    a.addEventListener('ended', () => this.#onEnded());
    a.addEventListener('error', () => this.#onError());
    this.#audio = a;
    this.#applyVolume();
    return a;
  }

  #onEnded(): void {
    const i = nextAfterEnd(this.index, this.tracks.length, this.loop);
    if (i < 0) {
      // End of the list: stay on the last track, stopped, at the start.
      this.playing = false;
      this.time = 0;
      if (this.#audio) this.#audio.currentTime = 0;
    } else if (i === this.index) {
      const a = this.#audio;
      if (a) a.currentTime = 0;
      void this.#start();
    } else this.#goto(i);
  }

  #onError(): void {
    const a = this.#audio;
    if (!a || !a.getAttribute('src') || !this.active) return;
    // The grant idles out after 10 minutes without a request (a long pause): get a fresh one once
    // and resume where we were. A file that never loaded is a decode failure instead.
    if (this.#loaded && !this.#retried) {
      this.#retried = true;
      void this.#load(this.time, this.playing || !a.paused, true);
      return;
    }
    this.#onFatal(this.track);
  }

  /** Grant + load the current track; `regrant` = same track again after its grant lapsed. */
  async #load(startAt: number, autoplay = true, regrant = false): Promise<void> {
    const t = this.track;
    if (!t) return;
    const seq = ++this.#seq;
    const a = this.#element();
    if (!regrant) this.#retried = false;
    this.#loaded = false;
    this.time = startAt;
    this.duration = 0;
    const old = this.#scope;
    const scope = newMediaScope('audio');
    let url: string | null = null;
    try {
      url = await mediaGrantOne(t.path, scope);
    } catch {
      url = null;
    }
    if (seq !== this.#seq) {
      void mediaRevoke(scope);
      return;
    }
    if (!url) {
      this.#onFatal(t);
      return;
    }
    this.#scope = scope;
    this.#pendingSeek = startAt;
    a.src = url;
    this.#applyVolume();
    if (old) void mediaRevoke(old);
    if (autoplay) await this.#start();
  }

  #onFatal(t: Track | undefined): void {
    if (!t) return;
    this.stop();
    toast.show(`Tidak bisa memutar ${t.name} di pemutar bawaan; dibuka dengan aplikasi bawaan.`);
    void shell.openFileExternal(t.path);
  }
}

export const audioPlayer = new AudioPlayerStore();
export { AudioPlayerStore };
