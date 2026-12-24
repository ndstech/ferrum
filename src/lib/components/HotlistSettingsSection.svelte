<script lang="ts">
  // "Hotlist" section of Settings (FER-458): where hotlist.json lives. The user can point it at a
  // synced folder (e.g. cloud drive). Changing it never overwrites silently: with no file at the new
  // place the hotlist is MOVED there (copied), with a hotlist already there the user chooses to USE
  // it. An unavailable file keeps the last good copy read-only until it can be read again.
  // FER-467 R7: the location must be really local; network drives, junctions/symlinks, reserved
  // device names and alternate data streams are refused with a reason.
  import { hotlist } from '../stores/hotlistStore.svelte';
  import { HotlistError, type HotlistStatus } from '../ipc/hotlist';
  import { t, type MessageKey } from '../i18n/index.svelte';

  let input = $state('');
  let editing = $state(false);
  let pending = $state<{ path: string | null; exists: boolean } | null>(null);
  let message = $state<MessageKey | null>(null);
  let busy = $state(false);

  const STATUS_TEXT: Partial<Record<HotlistStatus, MessageKey>> = {
    missing: 'hotlistSettings.status.missing',
    cloud: 'hotlistSettings.status.cloud',
    unreadable: 'hotlistSettings.status.unreadable',
    invalid: 'hotlistSettings.status.invalid',
    unsafe: 'hotlistSettings.status.unsafe',
  };

  /** FER-467 R7: why a location is refused. Shared by the check and by a refused saved location. */
  const LOCATION_PROBLEMS: Record<string, MessageKey> = {
    location_network: 'hotlistSettings.location_network',
    location_link: 'hotlistSettings.location_link',
    location_reserved: 'hotlistSettings.location_reserved',
    location_stream: 'hotlistSettings.location_stream',
  };

  const ERRORS: Record<string, MessageKey> = {
    invalid_path: 'hotlistSettings.invalid_path',
    target_unusable: 'hotlistSettings.target_unusable',
    target_exists: 'hotlistSettings.target_exists',
    target_missing: 'hotlistSettings.target_missing',
    parent_missing: 'hotlistSettings.parent_missing',
    unsupported: 'hotlistSettings.unsupported',
    ...LOCATION_PROBLEMS,
  };

  const where = $derived(hotlist.customLocation ?? t('hotlistSettings.default'));

  function fail(e: unknown) {
    message = ERRORS[e instanceof HotlistError ? e.kind : ''] ?? 'hotlistSettings.failed';
  }

  async function check(path: string | null) {
    busy = true;
    message = null;
    pending = null;
    try {
      pending = { path, exists: await hotlist.api.checkLocation(path) };
    } catch (e) {
      fail(e);
    } finally {
      busy = false;
    }
  }

  async function apply(mode: 'move' | 'use') {
    if (!pending) return;
    busy = true;
    try {
      hotlist.applyView(await hotlist.api.setLocation(pending.path, mode));
      message = mode === 'move' ? 'hotlistSettings.moved' : 'hotlistSettings.nowUsing';
      pending = null;
      editing = false;
    } catch (e) {
      fail(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="hot" id="settings-hotlist" data-cat="Hotlist">
  <div class="head">
    <div class="name">{t('hotlistSettings.title')}</div>
    <div class="desc">{t('hotlistSettings.desc')}</div>
  </div>

  <div class="where">
    <span class="mono" data-testid="hotlist-location">{where}</span>
    <button onclick={() => void hotlist.load()}>{t('hotlistSettings.reload')}</button>
    {#if !editing}
      <button
        onclick={() => {
          editing = true;
          input = hotlist.customLocation ?? '';
          pending = null;
          message = null;
        }}>{t('hotlistSettings.change')}</button
      >
    {/if}
    {#if hotlist.customLocation && !editing}
      <button onclick={() => void check(null)} disabled={busy}
        >{t('hotlistSettings.useDefault')}</button
      >
    {/if}
  </div>

  {#if editing}
    <div class="edit">
      <input
        aria-label={t('hotlistSettings.path')}
        bind:value={input}
        spellcheck="false"
        placeholder="D:\Drive\hotlist.json"
        onkeydown={(e) => {
          if (e.key === 'Enter') {
            e.preventDefault();
            void check(input.trim());
          }
        }}
      />
      <button onclick={() => void check(input.trim())} disabled={busy || input.trim() === ''}
        >{t('hotlistSettings.check')}</button
      >
      <button
        class="ghost"
        onclick={() => {
          editing = false;
          pending = null;
          message = null;
        }}>{t('common.cancel')}</button
      >
    </div>
  {/if}

  {#if pending}
    <div class="choice" role="group" aria-label={t('hotlistSettings.choice')}>
      {#if pending.exists}
        <p>{t('hotlistSettings.exists')}</p>
        <button class="primary" onclick={() => void apply('use')} disabled={busy}
          >{t('hotlistSettings.useExisting')}</button
        >
      {:else}
        <p>{t('hotlistSettings.noFile')}</p>
        <button class="primary" onclick={() => void apply('move')} disabled={busy}
          >{t('hotlistSettings.move')}</button
        >
      {/if}
      <button class="ghost" onclick={() => (pending = null)}>{t('common.cancel')}</button>
    </div>
  {/if}

  {#if message}<p class="msg" role="status">{t(message)}</p>{/if}
  {#if STATUS_TEXT[hotlist.status]}
    <p class="msg warn" role="status">{t(STATUS_TEXT[hotlist.status]!)}</p>
  {/if}
  {#if hotlist.locationProblem && LOCATION_PROBLEMS[hotlist.locationProblem]}
    <p class="msg warn" role="status" data-testid="location-problem">
      {t(LOCATION_PROBLEMS[hotlist.locationProblem])}
    </p>
  {/if}
</div>

<style>
  .hot {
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
  .where,
  .edit,
  .choice {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .mono {
    font-family: 'Geist Mono', monospace;
    font-size: calc(11.5px + var(--uiStep, 0px));
    color: var(--text2);
    word-break: break-all;
  }
  input {
    flex: 1;
    min-width: 200px;
    height: 26px;
    padding: 0 8px;
    border: 0;
    outline: 0;
    border-radius: var(--r);
    background: var(--bg);
    box-shadow: 0 0 0 1px var(--line);
    color: var(--text);
    font-size: calc(12.5px + var(--uiStep, 0px));
  }
  input:focus {
    box-shadow: 0 0 0 1.5px var(--accentLine);
  }
  p {
    margin: 0;
    font-size: calc(12px + var(--uiStep, 0px));
    color: var(--text2);
  }
  .warn {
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
