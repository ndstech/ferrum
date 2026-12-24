<script lang="ts">
  /** FER-609: "Updates" part of Settings. Absent while the build has no update key. */
  import { ui } from '../uiState.svelte';
  import { updates } from '../stores/updateStore.svelte';
  import { t } from '../i18n/index.svelte';
</script>

{#if updates.available}
  <div class="update-section" data-testid="update-settings-section">
    <h3>{t('update.section')}</h3>
    <label class="row">
      <span class="lbl">
        <span class="name">{t('update.check')}</span>
        <span class="desc">
          {t('update.check.desc')}
        </span>
      </span>
      <input
        type="checkbox"
        role="switch"
        aria-label={t('update.check')}
        checked={ui.checkForUpdates}
        onchange={(e) => (ui.checkForUpdates = (e.currentTarget as HTMLInputElement).checked)}
      />
    </label>
    <div class="row">
      <span class="lbl">
        <span class="name">{t('update.version', { version: updates.currentVersion })}</span>
        {#if updates.offer}
          <span class="desc"
            >{t('update.versionAvailable', { version: updates.offer.version })}</span
          >
        {/if}
        <span class="desc" role="status">{updates.message}</span>
      </span>
      <button
        type="button"
        disabled={updates.phase !== 'idle'}
        onclick={() => void updates.check()}
      >
        {updates.phase === 'checking' ? t('update.checking') : t('update.checkNow')}
      </button>
      {#if updates.offer}
        <button
          type="button"
          disabled={updates.phase !== 'idle'}
          onclick={() => void updates.install()}
        >
          {updates.phase === 'installing' ? t('update.downloading') : t('update.install')}
        </button>
      {/if}
    </div>
  </div>
{/if}

<style>
  .update-section {
    margin-top: 18px;
    padding-top: 14px;
    border-top: 1px solid var(--line);
  }
  h3 {
    margin: 0 0 4px;
    font-size: calc(14px + var(--uiStep, 0px));
    font-weight: 600;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 0;
  }
  .lbl {
    display: block;
    min-width: 0;
    flex: 1 1 auto;
  }
  .name {
    display: block;
    font-size: calc(13px + var(--uiStep, 0px));
    color: var(--text);
  }
  .desc {
    display: block;
    font-size: calc(11.5px + var(--uiStep, 0px));
    color: var(--text3);
    margin-top: 2px;
  }
  button {
    padding: 6px 12px;
    font-size: calc(12px + var(--uiStep, 0px));
    border: 1px solid var(--line);
    border-radius: var(--r);
    background: var(--hover);
    color: var(--text2);
    cursor: default;
    white-space: nowrap;
  }
  button:disabled {
    opacity: 0.5;
  }
</style>
