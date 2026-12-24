<script lang="ts">
  import { t } from '../i18n/index.svelte';
  /** First-run notice shown while recording is on until acknowledged once. */
  import { activity } from '../stores/activityStore.svelte';

  let { onsettings }: { onsettings?: () => void } = $props();
</script>

{#if activity.needsDisclosure}
  <div class="disclosure" role="region" aria-label={t('disclosure.label')}>
    <p>
      {t('disclosure.before')} <strong>{t('disclosure.only')}</strong>{t('disclosure.after', {
        days: activity.retentionDays,
      })}
    </p>
    <div class="actions">
      <button onclick={() => void activity.ackDisclosure().catch(() => undefined)}>
        {t('disclosure.ok')}
      </button>
      {#if onsettings}
        <button class="ghost" onclick={() => onsettings?.()}>{t('disclosure.privacy')}</button>
      {/if}
    </div>
  </div>
{/if}

<style>
  .disclosure {
    margin: 6px 8px;
    padding: 8px;
    border: 1px solid var(--line);
    border-radius: var(--r);
    background: var(--hover);
    font-size: 11.5px;
    color: var(--text2);
  }
  p {
    margin: 0 0 6px;
  }
  .actions {
    display: flex;
    gap: 6px;
  }
  button {
    height: 22px;
    padding: 0 8px;
    border: 1px solid var(--line);
    border-radius: var(--r);
    background: var(--elev);
    color: var(--text);
    font-size: 11.5px;
    cursor: default;
  }
  button.ghost {
    background: transparent;
    color: var(--text2);
  }
</style>
