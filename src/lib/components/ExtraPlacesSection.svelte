<script lang="ts">
  import { t } from '../i18n/index.svelte';
  /**
   * Sidebar Places > OneDrive and Linux (FER-603). Entries come from env / the WSL registry list;
   * clicking opens the path in the active pane through the normal (async) navigation, so a slow
   * or sleeping WSL distro never blocks the UI thread.
   */
  import { onMount } from 'svelte';
  import Icon from './Icon.svelte';
  import DevicesSection from './DevicesSection.svelte';
  import { ui } from '../uiState.svelte';
  import { isInTauri } from '../ipc/tauri';
  import { listPlaces, type PlaceDto } from '../ipc/places';
  import { activePane } from '../stores/panesRegistry.svelte';

  let onedrive = $state<PlaceDto[]>([]);
  let wsl = $state<PlaceDto[]>([]);

  onMount(() => {
    if (!isInTauri()) return;
    let alive = true;
    void listPlaces().then((p) => {
      if (!alive) return;
      onedrive = p.onedrive;
      wsl = p.wsl;
    });
    return () => {
      alive = false;
    };
  });

  const current = $derived(activePane()?.path ?? '');

  const same = (a: string, b: string): boolean =>
    a.replace(/[\\/]+$/, '').toLowerCase() === b.replace(/[\\/]+$/, '').toLowerCase();

  function open(p: PlaceDto) {
    const pane = activePane();
    if (!pane) return;
    pane.openPath?.(p.path);
    pane.focusList?.();
  }
</script>

{#snippet group(title: string, icon: string, items: PlaceDto[])}
  <div class="section" role="group" aria-label={title}>
    <div class="sectionTitle">{title}</div>
    {#each items as p (p.path)}
      <button
        class="item"
        class:current={same(p.path, current)}
        data-place={p.path}
        title={p.path}
        aria-current={same(p.path, current) ? 'true' : undefined}
        onclick={() => open(p)}
      >
        <span class="row">
          <span class="itemIcon"><Icon name={icon} size={15} /></span>
          <span class="label">{p.label}</span>
        </span>
      </button>
    {/each}
  </div>
{/snippet}

<!-- FER-605 -->
<DevicesSection />

<!-- FER-601 -->
<div class="section">
  <button class="item" onclick={() => (ui.recycleBinOpen = true)}>
    <span class="row">
      <span class="itemIcon"><Icon name="trash" size={15} /></span>
      <span class="label">{t('sidebar.recycleBin')}</span>
    </span>
  </button>
</div>

{#if ui.showOneDrivePlace && onedrive.length > 0}
  {@render group(t('sidebar.oneDrive'), 'cloud', onedrive)}
{/if}
{#if ui.showLinuxPlace && wsl.length > 0}
  {@render group(t('sidebar.linux'), 'terminal', wsl)}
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
