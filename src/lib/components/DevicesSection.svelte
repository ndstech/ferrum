<script lang="ts">
  /**
   * FER-605 sidebar Places > Devices: connected phones and cameras. Nothing is shown without one;
   * the list is read at start and when a device arrives or leaves (no polling).
   */
  import { onMount } from 'svelte';
  import Icon from './Icon.svelte';
  import { t } from '../i18n/index.svelte';
  import { isInTauri } from '../ipc/tauri';
  import { onPortableChanged, portableDevices, type PortableDevice } from '../ipc/portable';
  import { activePane } from '../stores/panesRegistry.svelte';

  let devices = $state<PortableDevice[]>([]);

  onMount(() => {
    if (!isInTauri()) return;
    let alive = true;
    let off: (() => void) | undefined;
    let seq = 0;
    const load = async () => {
      const mine = ++seq;
      const found = await portableDevices().catch(() => []);
      if (alive && mine === seq) devices = Array.isArray(found) ? found : [];
    };
    void onPortableChanged(() => void load()).then((stop) => {
      if (alive) off = stop;
      else stop();
    });
    void load();
    return () => {
      alive = false;
      off?.();
    };
  });

  const current = $derived((activePane()?.path ?? '').toLowerCase());

  function open(d: PortableDevice) {
    const pane = activePane();
    if (!pane) return;
    pane.openPath?.(d.path);
    pane.focusList?.();
  }
</script>

{#if devices.length > 0}
  <div class="section" role="group" aria-label={t('sidebar.devices')}>
    <div class="sectionTitle">{t('sidebar.devices')}</div>
    {#each devices as d (d.id)}
      {@const here = current.startsWith(d.path.toLowerCase())}
      <button
        class="item"
        class:current={here}
        title={d.name}
        aria-current={here ? 'true' : undefined}
        onclick={() => open(d)}
      >
        <span class="row">
          <span class="itemIcon"><Icon name="phone" size={15} /></span>
          <span class="label">{d.name}</span>
        </span>
      </button>
    {/each}
  </div>
{/if}

<style>
  .section {
    display: flex;
    flex-direction: column;
    gap: 1px;
  }
  .sectionTitle {
    padding: 6px 8px 4px;
    font-size: calc(11px + var(--uiStep, 0px));
    font-weight: 500;
    color: var(--text3);
  }
  .item {
    display: flex;
    padding: 5px 8px;
    border: 0;
    border-radius: var(--r);
    background: transparent;
    text-align: left;
    cursor: default;
  }
  .item:hover {
    background: var(--hover);
  }
  .item.current {
    background: var(--hover2);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    flex: 1;
    color: var(--text2);
  }
  .itemIcon {
    display: grid;
    place-items: center;
    flex: none;
  }
  .label {
    flex: 1;
    min-width: 0;
    font-size: calc(12.5px + var(--uiStep, 0px));
    color: var(--text);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
