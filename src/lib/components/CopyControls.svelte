<script lang="ts">
  import { t } from '../i18n/index.svelte';
  // FER-471: live thread/priority controls of one running copy job. The numbers come from the
  // backend (events + command results); a click only asks, it never assumes.
  import { ops } from '../stores/opsStore.svelte';
  import {
    COPY_THREADS_MAX,
    COPY_THREADS_MIN,
    mediaLabel,
    type CopyControlState,
    type CopyPriority,
  } from '../ipc/copyControl';

  let { control }: { control: CopyControlState } = $props();

  const id = $derived(control.operationId);
  const busy = $derived(control.activeWorkers !== control.threads);

  function setPriority(e: Event) {
    const priority = (e.currentTarget as HTMLSelectElement).value as CopyPriority;
    void ops.adjustCopy(id, { kind: 'priority', priority });
  }
</script>

<div class="copyCtl" role="group" aria-label={t('copyctl.group')}>
  <span class="lab">{t('copyctl.threads')}</span>
  <button
    class="step"
    aria-label={t('copyctl.fewer')}
    title={t('copyctl.fewerTitle')}
    disabled={control.threads <= COPY_THREADS_MIN}
    onclick={() => void ops.adjustCopy(id, { kind: 'down' })}>−</button
  >
  <span class="num mono" data-testid="copy-threads" aria-live="polite">{control.threads}</span>
  <button
    class="step"
    aria-label={t('copyctl.more')}
    title={t('copyctl.more')}
    disabled={control.threads >= COPY_THREADS_MAX}
    onclick={() => void ops.adjustCopy(id, { kind: 'up' })}>+</button
  >
  <label class="chk">
    <input
      type="checkbox"
      checked={control.auto}
      aria-label={t('copyctl.autoLabel')}
      onchange={(e) =>
        void ops.adjustCopy(id, {
          kind: 'auto',
          enabled: (e.currentTarget as HTMLInputElement).checked,
        })}
    />
    {t('copyctl.autoLabel')}
  </label>
  <span class="prio">
    <span class="lab">{t('copyctl.priority')}</span>
    <select aria-label={t('copyctl.priorityLabel')} value={control.priority} onchange={setPriority}>
      <option value="normal">{t('copyctl.normal')}</option>
      <option value="background">{t('copyctl.background')}</option>
    </select>
  </span>
</div>
<div class="hint" data-testid="copy-hint">
  {control.media === 'network'
    ? t('media.network')
    : control.media === 'ssd' || control.media === 'hdd'
      ? mediaLabel(control.media)
      : t('media.unknown')} · {busy
    ? t('copyctl.activeOf', { count: control.activeWorkers, total: control.threads })
    : t('copyctl.active', { count: control.activeWorkers })}{control.auto
    ? ` · ${t('copyctl.auto', { max: control.autoMax })}`
    : ''}
</div>

<style>
  .copyCtl {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    font-size: calc(11px + var(--uiStep, 0px));
    color: var(--text2);
  }
  .lab {
    color: var(--text3);
  }
  .prio {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    white-space: nowrap;
  }
  .step {
    width: 22px;
    height: 22px;
    display: grid;
    place-items: center;
    border: 1px solid var(--line);
    border-radius: var(--r);
    background: transparent;
    color: var(--text);
    cursor: default;
    line-height: 1;
    padding: 0;
  }
  .step:hover:not(:disabled) {
    background: var(--hover2);
  }
  .step:disabled {
    opacity: 0.4;
  }
  .num {
    min-width: 18px;
    text-align: center;
    color: var(--text);
  }
  .chk {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  select {
    font: inherit;
    color: var(--text);
    background: var(--elev);
    border: 1px solid var(--line);
    border-radius: var(--r);
    padding: 1px 4px;
  }
  .hint {
    font-size: calc(10.5px + var(--uiStep, 0px));
    color: var(--text3);
  }
</style>
