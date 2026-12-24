<script lang="ts">
  // "Indexer" section of Settings (FER-474, IDX-S1): status of the optional FerrumIndexer Windows
  // service and its privacy mode. Without the service Ferrum keeps working with its own scanning, so
  // every "not available" state is informational only. Changing the mode always goes through the
  // confirmation dialog below, which spells out the privacy consequence; lowering privacy also needs
  // UAC (the service only accepts it from an elevated administrator).
  import { onMount } from 'svelte';
  import {
    indexerSetMode,
    indexerStatus,
    IndexerError,
    UNAVAILABLE,
    readiness,
    squattedNote,
    type IndexerMode,
    type IndexerStatus,
  } from '../ipc/indexer';
  import { ui } from '../uiState.svelte';
  import { t, type MessageKey } from '../i18n/index.svelte';
  import { errorText } from '../i18n/errors';
  import { folderSizes } from '../stores/folderSizesStore.svelte';

  let status = $state<IndexerStatus>({ ...UNAVAILABLE, problem: null });
  let loading = $state(true);
  let busy = $state(false);
  let message = $state<(() => string) | null>(null);
  let pendingMode = $state<IndexerMode | null>(null);
  let understood = $state(false);
  let confirmEl: HTMLElement | undefined = $state();

  const MODE_TEXT: Record<IndexerMode, MessageKey> = {
    high_performance: 'indexer.mode.high_performance',
    shared: 'indexer.mode.shared',
  };

  const SCM_TEXT: Record<string, MessageKey> = {
    running: 'indexer.scm.running',
    stopped: 'indexer.scm.stopped',
    paused: 'indexer.scm.paused',
    start_pending: 'indexer.scm.start_pending',
    stop_pending: 'indexer.scm.stop_pending',
    pause_pending: 'indexer.scm.pause_pending',
    continue_pending: 'indexer.scm.continue_pending',
  };

  const ERRORS: Record<string, MessageKey> = {
    declined: 'indexer.error.declined',
    not_running: 'indexer.error.not_running',
    unsupported: 'indexer.error.unsupported',
    not_confirmed: 'indexer.error.not_confirmed',
  };

  const scmText = (state: string) => (SCM_TEXT[state] ? t(SCM_TEXT[state]) : state || '—');

  /** FER-476: honest index state — not installed, stopped, building (with progress), ready. */
  const indexText = $derived.by(() => {
    if (loading) return '';
    const r = readiness(status);
    if (r === 'not_installed') return t('indexer.index.not_installed');
    if (r === 'stopped') return t('indexer.index.stopped');
    if (r === 'degraded') return t('indexer.index.degraded');
    if (status.indexPaused) return t('indexer.index.paused');
    if (r === 'building') {
      const b = status.volumes.filter((v) => v.state === 'building');
      const pct = b.map((v) => `${v.letter}: ${Math.floor(v.progressPermille / 10)}%`).join(', ');
      return pct ? t('indexer.index.buildingPct', { progress: pct }) : t('indexer.index.building');
    }
    if (r === 'ready') return t('indexer.index.ready');
    return t('indexer.index.failed');
  });

  /** Short explanation of the current state when the service can't be used. */
  const note = $derived.by(() => {
    if (loading) return t('indexer.note.loading');
    if (status.problem === 'unsupported') return t('indexer.note.unsupported');
    const squatted = squattedNote(status);
    if (squatted) return squatted;
    if (status.problem === 'untrusted') return t('indexer.note.untrusted');
    if (!status.installed && status.problem === 'location') return t('indexer.note.location');
    if (!status.installed) return t('indexer.note.notInstalled');
    if (!status.reachable) return t('indexer.note.unreachable');
    return '';
  });

  const target = $derived<IndexerMode | null>(
    status.mode === 'shared'
      ? 'high_performance'
      : status.mode === 'high_performance'
        ? 'shared'
        : null,
  );

  async function refresh() {
    loading = true;
    try {
      status = await indexerStatus();
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    void refresh();
  });

  function ask(mode: IndexerMode) {
    message = null;
    understood = false;
    pendingMode = mode;
    queueMicrotask(() => confirmEl?.focus());
  }

  function cancel() {
    pendingMode = null;
  }

  async function apply() {
    const mode = pendingMode;
    if (!mode) return;
    if (mode === 'high_performance' && !understood) return;
    busy = true;
    pendingMode = null;
    try {
      const r = await indexerSetMode(mode, true);
      message = r.changed
        ? () => t('indexer.changed', { mode: t(MODE_TEXT[r.mode]) })
        : () => t('indexer.unchanged');
      // FER-477a: sizes (or refusals) of the previous mode must not linger.
      if (r.changed) folderSizes.clear();
    } catch (e) {
      const code = e instanceof IndexerError ? e.code : 'failed';
      message = () =>
        ERRORS[code] ? t(ERRORS[code]) : t('indexer.error.failed', { detail: errorText(e) });
    } finally {
      busy = false;
      await refresh();
    }
  }

  /** FER-477a: the folder-size column needs the High performance mode. */
  const folderSizeNote = $derived(
    !ui.indexerFolderSizes
      ? ''
      : status.reachable && status.mode === 'shared'
        ? t('indexer.folderNote.shared')
        : status.reachable
          ? ''
          : t('indexer.folderNote.stopped'),
  );

  function toggleFolderSizes(on: boolean) {
    ui.indexerFolderSizes = on;
    folderSizes.clear();
  }

  // Native listener (not Svelte's delegated `onkeydown`), so stopPropagation keeps Escape from
  // also reaching the Settings modal, which would close all of Settings.
  $effect(() => {
    const el = confirmEl;
    if (!el) return;
    el.addEventListener('keydown', onConfirmKey);
    return () => el.removeEventListener('keydown', onConfirmKey);
  });

  function onConfirmKey(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      // Close only this dialog, not the whole Settings modal.
      e.preventDefault();
      e.stopPropagation();
      cancel();
    }
  }
</script>

<div class="idx" id="settings-indexer" data-cat="Indexer">
  <div class="head">
    <div class="name">FerrumIndexer</div>
    <div class="desc">{t('indexer.desc')}</div>
  </div>

  <dl class="facts" data-testid="indexer-status">
    <dt>{t('indexer.service')}</dt>
    <dd>{t(status.installed ? 'indexer.installed' : 'indexer.notInstalled')}</dd>
    {#if status.installed}
      <dt>{t('indexer.status')}</dt>
      <dd>{scmText(status.scmState ?? '')}</dd>
    {/if}
    {#if status.reachable}
      <dt>{t('indexer.version')}</dt>
      <dd class="mono">{status.version ?? '—'}</dd>
      <dt>{t('indexer.modeLabel')}</dt>
      <dd data-testid="indexer-mode">{status.mode ? t(MODE_TEXT[status.mode]) : '—'}</dd>
    {/if}
    {#if indexText}
      <dt>{t('indexer.indexLabel')}</dt>
      <dd data-testid="indexer-index">{indexText}</dd>
      {#each status.volumes.filter((v) => v.state === 'error') as v (v.letter)}
        <dt>{v.letter}:</dt>
        <dd class="mono">{v.error}</dd>
      {/each}
    {/if}
  </dl>

  {#if note}<p class="msg" role="status">{note}</p>{/if}

  <div class="row">
    <button onclick={() => void refresh()} disabled={loading || busy}>{t('indexer.recheck')}</button
    >
    {#if status.reachable && target}
      <button onclick={() => ask(target)} disabled={busy}>
        {t(target === 'high_performance' ? 'indexer.toHigh' : 'indexer.toShared')}
      </button>
    {/if}
  </div>

  {#if message}<p class="msg" role="status" data-testid="indexer-message">{message()}</p>{/if}

  <label class="ack" data-testid="indexer-folder-sizes">
    <input
      type="checkbox"
      checked={ui.indexerFolderSizes}
      onchange={(e) => toggleFolderSizes((e.currentTarget as HTMLInputElement).checked)}
    />
    {t('indexer.folderSizes')}
  </label>
  {#if folderSizeNote}<p class="msg" role="status" data-testid="indexer-folder-sizes-note">
      {folderSizeNote}
    </p>{/if}

  <label class="ack" data-testid="indexer-sync-journal-skip">
    <input
      type="checkbox"
      checked={ui.syncJournalSkip}
      onchange={(e) => (ui.syncJournalSkip = (e.currentTarget as HTMLInputElement).checked)}
    />
    {t('indexer.journal')}
  </label>
  <p class="msg" data-testid="indexer-sync-journal-skip-risk">{t('indexer.journalRisk')}</p>

  {#if pendingMode}
    <div
      class="confirm"
      role="alertdialog"
      aria-modal="true"
      aria-labelledby="indexer-confirm-title"
      tabindex="-1"
      bind:this={confirmEl}
    >
      {#if pendingMode === 'high_performance'}
        <h4 id="indexer-confirm-title">{t('indexer.confirmHigh.title')}</h4>
        <ul>
          <li>
            {t('indexer.confirmHigh.allBefore')}
            <strong>{t('indexer.confirmHigh.allWord')}</strong>
            {t('indexer.confirmHigh.allAfter')}
          </li>
          <li>{t('indexer.confirmHigh.noFilter')}</li>
          <li>{t('indexer.confirmHigh.folderSizes')}</li>
          <li>{t('indexer.confirmHigh.ownPc')}</li>
          {#if !status.canLowerPrivacy}
            <li>{t('indexer.confirmHigh.uac')}</li>
          {/if}
        </ul>
        <label class="ack">
          <input type="checkbox" bind:checked={understood} />
          {t('indexer.confirmHigh.ack')}
        </label>
      {:else}
        <h4 id="indexer-confirm-title">{t('indexer.confirmShared.title')}</h4>
        <ul>
          <li>{t('indexer.confirmShared.filtered')}</li>
          <li>{t('indexer.confirmShared.profiles')}</li>
          <li>{t('indexer.confirmShared.slower')}</li>
        </ul>
      {/if}
      <div class="row end">
        <button class="ghost" onclick={cancel}>{t('indexer.confirm.cancel')}</button>
        <button
          class="primary"
          onclick={() => void apply()}
          disabled={busy || (pendingMode === 'high_performance' && !understood)}
          >{t('indexer.confirm.apply')}</button
        >
      </div>
    </div>
  {/if}
</div>

<style>
  .idx {
    margin-top: 18px;
    padding-top: 14px;
    border-top: 1px solid var(--line);
    display: flex;
    flex-direction: column;
    gap: 8px;
    scroll-margin-top: 8px;
  }
  .name {
    font-size: calc(13px + var(--uiStep, 0px));
    color: var(--text);
  }
  .desc {
    font-size: calc(11.5px + var(--uiStep, 0px));
    color: var(--text3);
  }
  .facts {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 4px 14px;
    margin: 0;
    font-size: calc(12px + var(--uiStep, 0px));
  }
  dt {
    color: var(--text3);
  }
  dd {
    margin: 0;
    color: var(--text);
  }
  .mono {
    font-family: 'Geist Mono', monospace;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .end {
    justify-content: flex-end;
  }
  .msg {
    margin: 0;
    font-size: calc(12px + var(--uiStep, 0px));
    color: var(--text2);
  }
  .confirm {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px 14px;
    border-radius: var(--r);
    background: var(--bg);
    box-shadow: 0 0 0 1px var(--accentLine);
    outline: 0;
  }
  h4 {
    margin: 0;
    font-size: calc(13px + var(--uiStep, 0px));
    color: var(--text);
  }
  ul {
    margin: 0;
    padding-left: 18px;
    font-size: calc(12px + var(--uiStep, 0px));
    color: var(--text2);
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .ack {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: calc(12px + var(--uiStep, 0px));
    color: var(--text);
  }
  button {
    height: 26px;
    padding: 0 12px;
    border: 0;
    border-radius: var(--r);
    background: var(--hover2);
    color: var(--text);
    font-size: calc(12px + var(--uiStep, 0px));
    cursor: default;
  }
  button:disabled {
    opacity: 0.5;
  }
  .primary {
    background: var(--accent);
    color: #fff;
  }
  .ghost {
    background: transparent;
    color: var(--text2);
  }
</style>
