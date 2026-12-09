<script lang="ts">
  import { audioPlayer as player } from '../stores/audioPlayerStore.svelte';
  import { formatTime, playerBarKey, VOLUME_STEP } from '../audioPlayer';

  /** Space / arrows / M / N / P while the bar has focus; Esc hands the focus back to the pane. */
  function onKeydown(e: KeyboardEvent) {
    const action = playerBarKey(e);
    if (!action) return;
    // A focused button keeps Space/Enter for its own click.
    if ((e.target as HTMLElement).tagName === 'BUTTON' && (e.key === ' ' || e.key === 'Enter')) {
      return;
    }
    e.preventDefault();
    switch (action) {
      case 'toggle':
        return player.toggle();
      case 'seekBack':
        return player.seekBy(-5);
      case 'seekForward':
        return player.seekBy(5);
      case 'volumeUp':
        return player.volumeBy(VOLUME_STEP);
      case 'volumeDown':
        return player.volumeBy(-VOLUME_STEP);
      case 'mute':
        return player.toggleMute();
      case 'next':
        return player.next();
      case 'previous':
        return player.previous();
      case 'leave':
        return player.focusPane();
    }
  }

  function onVolumeWheel(e: WheelEvent) {
    e.preventDefault();
    player.volumeBy(e.deltaY < 0 ? VOLUME_STEP : -VOLUME_STEP);
  }

  const shownVolume = $derived(player.muted ? 0 : player.volume);
</script>

{#if player.active}
  <!-- Docked, non-modal: music keeps playing while the panes browse. -->
  <div
    class="bar"
    role="toolbar"
    aria-label="Audio player"
    tabindex="0"
    data-testid="audio-player"
    onkeydown={onKeydown}
  >
    <button
      type="button"
      class="btn"
      title="Previous (P)"
      aria-label="Previous track"
      data-testid="audio-prev"
      onclick={() => player.previous()}>⏮</button
    >
    <button
      type="button"
      class="btn play"
      title={player.playing ? 'Pause (Space)' : 'Play (Space)'}
      aria-label={player.playing ? 'Pause' : 'Play'}
      data-testid="audio-toggle"
      onclick={() => player.toggle()}>{player.playing ? '⏸' : '▶'}</button
    >
    <button
      type="button"
      class="btn"
      title="Next (N)"
      aria-label="Next track"
      data-testid="audio-next"
      disabled={!player.hasNext}
      onclick={() => player.next()}>⏭</button
    >
    <span class="name" title={player.track?.path} data-testid="audio-name"
      >{player.track?.name}</span
    >
    <span class="pos mono" data-testid="audio-index">{player.index + 1}/{player.tracks.length}</span
    >
    <span class="time mono" data-testid="audio-time"
      >{formatTime(player.time)} / {formatTime(player.duration || NaN)}</span
    >
    <input
      class="seek"
      type="range"
      min="0"
      max={player.duration || 0}
      step="0.1"
      value={player.time}
      aria-label="Seek"
      data-testid="audio-seek"
      disabled={!player.duration}
      oninput={(e) => player.seekTo(e.currentTarget.valueAsNumber)}
    />
    <button
      type="button"
      class="btn"
      class:on={player.muted || player.volume === 0}
      title={player.muted ? 'Unmute (M)' : 'Mute (M)'}
      aria-label={player.muted ? 'Unmute' : 'Mute'}
      aria-pressed={player.muted}
      data-testid="audio-mute"
      onclick={() => player.toggleMute()}>{shownVolume === 0 ? '🔇' : '🔊'}</button
    >
    <span class="volwrap" onwheel={onVolumeWheel}>
      <input
        class="vol"
        type="range"
        min="0"
        max="1"
        step="0.01"
        value={shownVolume}
        aria-label="Volume"
        data-testid="audio-volume"
        oninput={(e) => player.setVolume(e.currentTarget.valueAsNumber)}
      />
    </span>
    <button
      type="button"
      class="btn"
      class:on={player.loop}
      title="Loop the track list"
      aria-label="Loop"
      aria-pressed={player.loop}
      data-testid="audio-loop"
      onclick={() => player.toggleLoop()}>🔁</button
    >
    <button
      type="button"
      class="btn"
      title="Stop and close"
      aria-label="Close player"
      data-testid="audio-close"
      onclick={() => player.stop()}>✕</button
    >
  </div>
{/if}

<style>
  .bar {
    flex: none;
    height: 34px;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 8px;
    background: var(--win);
    border-top: 1px solid var(--line);
    color: var(--text);
    font-size: calc(12px + var(--uiStep, 0px));
    overflow: hidden;
  }
  .bar:focus-visible {
    outline: 1px solid var(--accent, currentColor);
    outline-offset: -1px;
  }
  .btn {
    flex: none;
    min-width: 26px;
    height: 24px;
    padding: 0 6px;
    border: 0;
    border-radius: var(--r);
    background: transparent;
    color: var(--text2);
    cursor: default;
  }
  .btn:hover:not(:disabled) {
    background: var(--hover2);
    color: var(--text);
  }
  .btn:disabled {
    opacity: 0.4;
  }
  .btn.on {
    color: var(--text);
    background: var(--hover2);
  }
  .name {
    flex: 0 1 260px;
    min-width: 60px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pos,
  .time {
    flex: none;
    color: var(--text3);
    white-space: nowrap;
  }
  .seek {
    flex: 1 1 120px;
    min-width: 60px;
  }
  .volwrap {
    flex: none;
    display: flex;
    width: 80px;
  }
  .vol {
    width: 100%;
  }
</style>
