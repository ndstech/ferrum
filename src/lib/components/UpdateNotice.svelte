<script lang="ts">
  /**
   * FER-609: a newer version was found. Not modal and never takes the focus; nothing is downloaded
   * before the Update button. The release notes are untrusted: MarkdownText renders text only.
   */
  import MarkdownText from './ai/MarkdownText.svelte';
  import { updates } from '../stores/updateStore.svelte';
  import { t } from '../i18n/index.svelte';

  const installing = $derived(updates.phase === 'installing');
</script>

{#if updates.available && updates.offer && !updates.dismissed}
  <section class="notice" aria-label={t('update.notice')} data-testid="update-notice">
    <h3>{t('update.notice.title', { version: updates.offer.version })}</h3>
    <p class="sub">{t('update.notice.sub', { version: updates.currentVersion })}</p>
    {#if updates.offer.notes}
      <div class="notes"><MarkdownText text={updates.offer.notes} /></div>
    {/if}
    {#if updates.message}
      <p class="msg" role="alert">{updates.message}</p>
    {/if}
    <div class="actions">
      <button type="button" disabled={installing} onclick={() => (updates.dismissed = true)}>
        {t('update.later')}
      </button>
      <button
        type="button"
        class="primary"
        disabled={updates.phase !== 'idle'}
        onclick={() => void updates.install()}
      >
        {installing ? t('update.downloading') : t('update.install')}
      </button>
    </div>
  </section>
{/if}

<style>
  .notice {
    position: fixed;
    right: 14px;
    bottom: 44px;
    width: min(360px, calc(100vw - 28px));
    z-index: 55;
    padding: 12px 14px;
    border-radius: 8px;
    background: var(--elev);
    color: var(--text);
    border: 1px solid var(--line);
    box-shadow: var(--shadow);
    font-size: calc(12px + var(--uiStep, 0px));
  }
  h3 {
    margin: 0;
    font-size: calc(13.5px + var(--uiStep, 0px));
  }
  .sub {
    margin: 3px 0 8px;
    color: var(--text3);
  }
  .notes {
    max-height: 180px;
    overflow: auto;
    margin-bottom: 8px;
  }
  .msg {
    margin: 0 0 8px;
    color: var(--redInk);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 6px;
  }
  button {
    padding: 5px 12px;
    border: 1px solid var(--line);
    border-radius: var(--r);
    background: var(--hover);
    color: var(--text2);
    font: inherit;
    cursor: default;
  }
  button.primary {
    background: var(--accent);
    color: #fff;
    border-color: transparent;
  }
  button:disabled {
    opacity: 0.5;
  }
</style>
