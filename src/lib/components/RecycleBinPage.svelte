<script lang="ts">
  /**
   * FER-601: the Recycle Bin view, a full page like Activity. Lists what the current user deleted on
   * local drives; restores (with the shared Skip / Overwrite / Rename conflict dialog), deletes for
   * good and empties. Permanent delete and Empty always ask first. Actions work on the selected rows
   * that are visible: a row hidden by the filter is never touched.
   */
  import { onMount } from 'svelte';
  import { SvelteSet } from 'svelte/reactivity';
  import Icon from './Icon.svelte';
  import Mnemonic from './Mnemonic.svelte';
  import { dialog } from '../dialogKit';
  import { formatDate, formatSize } from '../format';
  import { visibleRange, rangeToShow, ROW_H } from '../virtual';
  import { dialogs } from '../stores/dialogStore.svelte';
  import { toast } from '../stores/toastStore.svelte';
  import { activePane, inactivePane } from '../stores/panesRegistry.svelte';
  import {
    recycleDelete,
    recycleEmpty,
    recycleList,
    recycleRestore,
    recycleRestorePlan,
    type RecycleEntry,
    type RecycleFailure,
    type RestorePolicy,
  } from '../ipc/recycleBin';
  import { DEFAULT_SORT, nextSort, visibleEntries, type RecycleSortKey } from '../recycleBin/model';

  let { onclose }: { onclose?: () => void } = $props();

  const COLUMNS: { key: RecycleSortKey; label: string }[] = [
    { key: 'name', label: 'Name' },
    { key: 'location', label: 'Original location' },
    { key: 'deleted', label: 'Date deleted' },
    { key: 'size', label: 'Size' },
  ];

  let entries = $state.raw<RecycleEntry[]>([]);
  let unreadable = $state(0);
  let loading = $state(true);
  let working = $state(false);
  let loadError = $state('');
  let filter = $state('');
  let sort = $state(DEFAULT_SORT);
  const selected = new SvelteSet<string>();
  let cursor = $state(0);
  let anchor = 0;
  let scrollTop = $state(0);
  let viewH = $state(0);
  let listEl = $state<HTMLDivElement | undefined>();
  let modalEl = $state<HTMLDivElement | undefined>();

  const rows = $derived(visibleEntries(entries, filter, sort));
  const chosen = $derived(rows.filter((e) => selected.has(e.id)));
  const range = $derived(visibleRange(scrollTop, viewH || 400, rows.length));
  const busy = $derived(loading || working);

  async function load() {
    loading = true;
    loadError = '';
    try {
      const listing = await recycleList();
      entries = listing.entries;
      unreadable = listing.unreadable;
      const known = new Set(entries.map((e) => e.id));
      for (const id of selected) if (!known.has(id)) selected.delete(id);
    } catch (e) {
      loadError = message(e);
      entries = [];
      selected.clear();
    } finally {
      loading = false;
      cursor = Math.min(cursor, Math.max(0, rows.length - 1));
    }
  }

  onMount(() => {
    void load();
    listEl?.focus();
  });

  const message = (e: unknown) => (e instanceof Error ? e.message : String(e));
  const items = (n: number) => (n === 1 ? '1 item' : `${n} items`);

  function showFailures(title: string, failed: RecycleFailure[]) {
    if (failed.length === 0) return;
    const lines = failed.slice(0, 10).map((f) => (f.name ? `${f.name}: ${f.message}` : f.message));
    if (failed.length > 10) lines.push(`… and ${failed.length - 10} more`);
    dialogs.open({ kind: 'error', title, message: lines.join('\n') });
  }

  /** One backend action at a time; the list is read again afterwards, whatever happened. */
  async function run(title: string, action: () => Promise<void>) {
    if (working) return;
    working = true;
    try {
      await action();
    } catch (e) {
      dialogs.open({ kind: 'error', title, message: message(e) });
    } finally {
      working = false;
      await load();
    }
  }

  async function doRestore(
    ids: string[],
    targetDir: string | undefined,
    policy: RestorePolicy,
    conflictIds: string[],
  ) {
    await run('Restore', async () => {
      const report = await recycleRestore(ids, targetDir, policy, conflictIds);
      const parts = [`Restored ${items(report.restored)}`];
      if (report.renamed) parts.push(`${report.renamed} renamed`);
      if (report.skipped) parts.push(`${report.skipped} skipped`);
      toast.show(parts.join(', '));
      showFailures('Some items were not restored', report.failed);
    });
  }

  /** Ask the backend what would collide, then ask the user once for the whole batch. */
  async function restore(ids: string[], targetDir?: string) {
    if (ids.length === 0 || working) return;
    working = true;
    try {
      const plan = await recycleRestorePlan(ids, targetDir);
      const blocked = new Set(plan.blocked.map((b) => b.id));
      const possible = ids.filter((id) => !blocked.has(id));
      working = false;
      if (possible.length === 0) {
        showFailures('These items cannot be restored', plan.blocked);
        return;
      }
      const go = async (policy: RestorePolicy, conflictIds: string[]) => {
        // Blocked items go along, so the report names them.
        await doRestore(ids, targetDir, policy, conflictIds);
      };
      if (plan.conflicts.length === 0) {
        await go('skip', []);
        return;
      }
      const destinations = [...new Set(plan.conflicts.map((c) => c.destination))];
      dialogs.open({
        kind: 'extractConflicts',
        title: 'Restore conflicts',
        confirmLabel: 'Res&tore',
        target: targetDir ?? 'the original location',
        conflicts: destinations.map((d) => ({ memberPath: d, destinationPath: d })),
        run: (policy) => {
          dialogs.close();
          void go(
            policy,
            plan.conflicts.map((c) => c.id),
          );
        },
      });
    } catch (e) {
      working = false;
      dialogs.open({ kind: 'error', title: 'Restore', message: message(e) });
    }
  }

  const restoreSelected = () => void restore(chosen.map((e) => e.id));

  function restoreToFolder() {
    const ids = chosen.map((e) => e.id);
    if (ids.length === 0) return;
    dialogs.open({
      kind: 'restoreTarget',
      count: ids.length,
      initial: inactivePane()?.path ?? activePane()?.path ?? '',
      run: (dir) => void restore(ids, dir),
    });
  }

  function askDelete() {
    const targets = chosen;
    if (targets.length === 0 || working) return;
    dialogs.open({
      kind: 'confirmDanger',
      title: 'Delete permanently',
      message: `Permanently delete ${items(targets.length)}? This cannot be undone.`,
      items: targets.map((e) => e.originalPath),
      confirmLabel: 'Delete permanently',
      run: () =>
        void run('Delete permanently', async () => {
          const report = await recycleDelete(targets.map((e) => e.id));
          toast.show(`Deleted ${items(report.deleted)} permanently`);
          showFailures('Some items were not deleted', report.failed);
        }),
    });
  }

  function askEmpty() {
    if (working) return;
    dialogs.open({
      kind: 'confirmDanger',
      title: 'Empty Recycle Bin',
      message: `Permanently delete everything in the Recycle Bin on all drives (${items(entries.length)} listed)? This cannot be undone.`,
      items: [],
      confirmLabel: 'Empty Recycle Bin',
      run: () =>
        void run('Empty Recycle Bin', async () => {
          await recycleEmpty();
          toast.show('Recycle Bin emptied');
        }),
    });
  }

  function selectOnly(index: number) {
    selected.clear();
    const row = rows[index];
    if (row) selected.add(row.id);
  }

  function selectSpan(from: number, to: number) {
    selected.clear();
    for (let i = Math.min(from, to); i <= Math.max(from, to); i++) {
      if (rows[i]) selected.add(rows[i].id);
    }
  }

  function toggle(index: number) {
    const id = rows[index]?.id;
    if (!id) return;
    if (!selected.delete(id)) selected.add(id);
  }

  function click(e: MouseEvent, index: number) {
    if (e.shiftKey) selectSpan(anchor, index);
    else {
      if (e.ctrlKey || e.metaKey) toggle(index);
      else selectOnly(index);
      anchor = index;
    }
    cursor = index;
    listEl?.focus();
  }

  function move(to: number, extend: boolean) {
    if (rows.length === 0) return;
    cursor = Math.max(0, Math.min(rows.length - 1, to));
    if (extend) selectSpan(anchor, cursor);
    else {
      anchor = cursor;
      selectOnly(cursor);
    }
    const top = rangeToShow(cursor, listEl?.scrollTop ?? 0, viewH);
    if (top !== null && listEl) listEl.scrollTop = top;
  }

  function onListKey(e: KeyboardEvent) {
    if (e.altKey) return;
    const page = Math.max(1, Math.floor((viewH || 400) / ROW_H) - 1);
    const ctrl = e.ctrlKey || e.metaKey;
    if (ctrl && e.key.toLowerCase() === 'a') {
      for (const r of rows) selected.add(r.id);
    } else if (ctrl) return;
    else if (e.key === 'ArrowDown') move(cursor + 1, e.shiftKey);
    else if (e.key === 'ArrowUp') move(cursor - 1, e.shiftKey);
    else if (e.key === 'PageDown') move(cursor + page, e.shiftKey);
    else if (e.key === 'PageUp') move(cursor - page, e.shiftKey);
    else if (e.key === 'Home') move(0, e.shiftKey);
    else if (e.key === 'End') move(rows.length - 1, e.shiftKey);
    else if (e.key === ' ' || e.key === 'Insert') toggle(cursor);
    else if (e.key === 'Delete') {
      if (!e.repeat) askDelete();
    } else if (e.key === 'Enter') {
      if (!e.repeat) restoreSelected();
    } else return;
    e.preventDefault();
    e.stopPropagation();
  }

  const pageOpts = {
    modal: false,
    trap: true,
    initial: () => listEl ?? modalEl,
    onEscape: () => onclose?.(),
  };
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="scrim" onmousedown={() => onclose?.()}></div>
<div
  class="modal"
  role="dialog"
  aria-modal="true"
  aria-label="Recycle Bin"
  tabindex="-1"
  bind:this={modalEl}
  use:dialog={pageOpts}
>
  <header>
    <h2>Recycle Bin</h2>
    <button class="icon" title="Close" aria-label="Close" onclick={() => onclose?.()}>
      <Icon name="close" size={11} />
    </button>
  </header>

  <div class="toolbar">
    <button type="button" disabled={busy || chosen.length === 0} onclick={restoreSelected}>
      <Mnemonic label="&Restore" />
    </button>
    <button type="button" disabled={busy || chosen.length === 0} onclick={restoreToFolder}>
      <Mnemonic label="Restore &to..." />
    </button>
    <button type="button" class="danger" disabled={busy || chosen.length === 0} onclick={askDelete}>
      <Mnemonic label="&Delete permanently" />
    </button>
    <input
      type="search"
      aria-label="Filter"
      placeholder="Filter by name or location"
      spellcheck="false"
      bind:value={filter}
      oninput={() => {
        cursor = 0;
        anchor = 0;
        if (listEl) listEl.scrollTop = 0;
      }}
    />
    <button type="button" disabled={busy} onclick={() => void load()}>
      <Mnemonic label="Re&fresh" />
    </button>
    <button
      type="button"
      class="danger"
      disabled={busy || (entries.length === 0 && unreadable === 0)}
      onclick={askEmpty}
    >
      <Mnemonic label="&Empty Recycle Bin" />
    </button>
  </div>

  {#if loadError}<p class="banner error" role="alert">{loadError}</p>{/if}
  {#if unreadable > 0}
    <p class="banner" role="status">{items(unreadable)} could not be read and is not listed.</p>
  {/if}

  <div class="table">
    <div class="row head">
      {#each COLUMNS as c (c.key)}
        <button
          type="button"
          class="col {c.key}"
          aria-label="Sort by {c.label}"
          aria-pressed={sort.key === c.key}
          onclick={() => (sort = nextSort(sort, c.key))}
        >
          {c.label}{sort.key === c.key ? (sort.dir === 1 ? ' ▲' : ' ▼') : ''}
        </button>
      {/each}
    </div>
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <div
      class="body"
      role="listbox"
      aria-label="Deleted items"
      aria-multiselectable="true"
      aria-busy={busy}
      tabindex="0"
      bind:this={listEl}
      bind:clientHeight={viewH}
      onscroll={() => (scrollTop = listEl?.scrollTop ?? 0)}
      onkeydown={onListKey}
    >
      <div class="spacer" style:height="{rows.length * ROW_H}px">
        {#each rows.slice(range.start, range.end) as entry, i (entry.id)}
          {@const index = range.start + i}
          <div
            class="row item"
            role="option"
            tabindex="-1"
            aria-selected={selected.has(entry.id)}
            class:cursor={index === cursor}
            style:top="{index * ROW_H}px"
            title={entry.originalPath}
            onclick={(e) => click(e, index)}
          >
            <span class="col name">
              <Icon name={entry.isDir ? 'tree' : 'trash'} size={13} />
              <span class="text">{entry.name}</span>
            </span>
            <span class="col location"><span class="text">{entry.originalDir}</span></span>
            <span class="col deleted">{formatDate(entry.deletedMs)}</span>
            <span class="col size">{formatSize(entry.size)}</span>
          </div>
        {/each}
      </div>
    </div>
  </div>

  <p class="meta" role="status">
    {#if loading}
      Loading…
    {:else if entries.length === 0}
      The Recycle Bin is empty.
    {:else if rows.length === 0}
      No item matches the filter.
    {:else}
      {items(rows.length)}{chosen.length > 0 ? `, ${chosen.length} selected` : ''}
    {/if}
  </p>
</div>

<style>
  /* Below the shared dialogs (60/61), which this page opens. */
  .scrim {
    position: fixed;
    inset: 0;
    background: var(--scrim);
    z-index: 50;
    animation: fmFade 140ms ease-out;
  }
  .modal {
    position: fixed;
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    width: min(960px, 96vw);
    height: min(720px, 88vh);
    padding: 16px;
    border-radius: calc(var(--rl) + 2px);
    background: var(--elev);
    box-shadow: var(--shadow);
    z-index: 51;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  h2 {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }
  button {
    height: 26px;
    padding: 0 12px;
    border: 0;
    border-radius: var(--r);
    background: var(--hover2);
    color: var(--text2);
    font-size: 12px;
    cursor: default;
  }
  button:hover:not(:disabled) {
    color: var(--text);
  }
  button:disabled {
    opacity: 0.45;
  }
  button.danger {
    color: var(--redInk);
  }
  .icon {
    width: 24px;
    padding: 0;
    display: grid;
    place-items: center;
    background: transparent;
    color: var(--text3);
  }
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
  }
  input {
    flex: 1;
    min-width: 140px;
    height: 26px;
    padding: 0 8px;
    border: 0;
    border-radius: var(--r);
    background: var(--bg);
    box-shadow: 0 0 0 1px var(--line2);
    color: var(--text);
    font-size: 12px;
  }
  .banner,
  .meta {
    margin: 0;
    font-size: 12px;
    color: var(--text3);
  }
  .banner.error {
    color: var(--redInk);
  }
  .table {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    border: 1px solid var(--line);
    border-radius: var(--r);
  }
  .row {
    display: grid;
    grid-template-columns: minmax(0, 2fr) minmax(0, 3fr) 130px 80px;
    align-items: center;
  }
  .row.head {
    border-bottom: 1px solid var(--line);
  }
  .row.head button {
    background: transparent;
    border-radius: 0;
    padding: 0 8px;
    text-align: left;
    color: var(--text3);
  }
  .body {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }
  .spacer {
    position: relative;
  }
  .row.item {
    position: absolute;
    left: 0;
    right: 0;
    height: 26px;
    font-size: 12px;
    color: var(--text2);
    cursor: default;
  }
  .row.item:hover {
    background: var(--hover);
  }
  .row.item[aria-selected='true'] {
    background: var(--hover2);
    color: var(--text);
  }
  .body:focus-visible .row.item.cursor {
    outline: 1px solid var(--accent);
    outline-offset: -1px;
  }
  .col {
    min-width: 0;
    padding: 0 8px;
    display: flex;
    align-items: center;
    gap: 6px;
    white-space: nowrap;
    overflow: hidden;
  }
  .text {
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
