<script lang="ts">
  import { t, type MessageKey } from '../i18n/index.svelte';
  import { dialog } from '../dialogKit';
  import Mnemonic from './Mnemonic.svelte';
  import { propertiesStore as store, systemInfo } from '../stores/propertiesStore.svelte';
  import { formatSize } from '../format';

  const d = $derived(store.current);
  const p = $derived(store.properties);
  const sys = $derived(d?.kind === 'system' ? systemInfo() : null);

  const notSupported = $derived(store.errorCode === 'unsupported');
  const choice = $derived(store.attributeChoice);

  /** `rw-r-----` style string plus the octal bits, e.g. `rw-r----- (0640)`. */
  function fmtMode(mode: number): string {
    const bits = 'rwxrwxrwx';
    let out = '';
    for (let i = 0; i < 9; i++) out += mode & (1 << (8 - i)) ? bits[i] : '-';
    return `${out} (${(mode & 0o7777).toString(8).padStart(4, '0')})`;
  }

  function fmtFlags(e: { readOnly: boolean; hidden: boolean; system: boolean }): string {
    const flags = [
      e.readOnly && t('props.flag.readOnly'),
      e.hidden && t('props.flag.hidden'),
      e.system && t('props.flag.system'),
    ].filter(Boolean);
    return flags.length > 0 ? flags.join(', ') : t('props.flag.none');
  }

  const kindLabel: Record<string, MessageKey> = {
    file: 'props.kind.file',
    dir: 'props.kind.dir',
    symlink: 'props.kind.symlink',
    other: 'props.kind.other',
  };

  function fmtDate(ms: number): string {
    if (!ms) return '—';
    const date = new Date(ms);
    const pad = (n: number) => String(n).padStart(2, '0');
    return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
  }

  // FER-577: Esc closes (closing the occupied-space dialog cancels the walk). Enter from the
  // dialog / a checkbox is the safe forward step: close the read-only sheets, "Review" for
  // attributes. It never applies attribute changes and never interrupts a running walk.
  const dialogOpts = {
    onEscape: () => store.close(),
    onEnter: () => {
      if (!d) return;
      if (d.kind === 'attributes') {
        if (
          store.attributeStage === 'edit' &&
          !store.busy &&
          store.attributesSupported &&
          store.hasAttributeChanges
        )
          store.reviewAttributes();
      } else if (d.kind === 'occupied') {
        if (!store.loading) store.close();
      } else store.close();
    },
  };
</script>

{#if d}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="scrim" onmousedown={() => store.close()}></div>
  <div
    class="modal"
    role="dialog"
    aria-modal="true"
    aria-label={d.kind === 'properties'
      ? t('props.title')
      : d.kind === 'attributes'
        ? t('props.attributesTitle')
        : d.kind === 'occupied'
          ? t('props.occupiedTitle')
          : d.kind === 'volume'
            ? t('props.volumeTitle')
            : t('props.systemTitle')}
    tabindex="-1"
    use:dialog={dialogOpts}
  >
    {#if d.kind === 'properties'}
      <h2>{t('props.title')}</h2>
      {#if store.loading}
        <p class="dim">{t('props.reading')}</p>
      {:else if p}
        <p class="mono path">{p.path}</p>
        <dl class="grid">
          <dt>{t('props.type')}</dt>
          <dd>
            {kindLabel[p.kind] ? t(kindLabel[p.kind]) : p.kind}{p.symlinkTarget
              ? ` → ${p.symlinkTarget}`
              : ''}
          </dd>
          <dt>{t('props.size')}</dt>
          <dd>
            {p.kind === 'dir'
              ? '—'
              : `${formatSize(p.size)} (${t('props.bytes', { value: p.size.toLocaleString() })})`}
          </dd>
          <dt>{t('props.onDisk')}</dt>
          <dd>
            {#if p.kind !== 'dir' && p.allocatedSupported}
              {formatSize(p.allocatedBytes)} ({t('props.bytes', {
                value: p.allocatedBytes.toLocaleString(),
              })})
            {:else}
              {formatSize(p.size)}<span class="dim"> {t('props.logical')}</span>
            {/if}
          </dd>
          <dt>{t('props.created')}</dt>
          <dd>{fmtDate(p.createdMs)}</dd>
          <dt>{t('props.modified')}</dt>
          <dd>{fmtDate(p.modifiedMs)}</dd>
          <dt>{t('props.accessed')}</dt>
          <dd>{fmtDate(p.accessedMs)}</dd>
          <dt>{t('props.attributes')}</dt>
          <dd>{fmtFlags(p)}</dd>
          <dt>{t('props.permissions')}</dt>
          <dd>
            {#if p.mode !== undefined}
              <span class="mono">{fmtMode(p.mode)}</span>
            {:else}
              <span class="dim">{t('props.notReported')}</span>
            {/if}
          </dd>
        </dl>
      {/if}
      <div class="actions">
        <button class="ghost" onclick={() => store.close()}>{t('common.close')}</button>
      </div>
    {:else if d.kind === 'attributes'}
      <h2>{t('props.attributesTitle')}</h2>
      {#if store.loading}
        <p class="dim">{t('props.reading')}</p>
      {:else if store.attributeItems.length > 0}
        {#if !store.attributesSupported}
          <div class="notice" role="status">
            <strong>{t('props.unsupportedTitle')}</strong>
            <p>{t('props.unsupportedBody')}</p>
          </div>
        {/if}
        {#if store.attributeStage === 'edit'}
          <p class="dim">{t('props.selected', { count: store.attributeItems.length })}</p>
          <div class="attrs">
            <label class="check">
              <input
                type="checkbox"
                checked={choice.readOnly === true}
                indeterminate={choice.readOnly === null}
                disabled={store.busy || !store.attributesSupported}
                onchange={(e) => (store.attributeChoice.readOnly = e.currentTarget.checked)}
              />
              <Mnemonic label={t('props.readOnlyBox')} />
            </label>
            <label class="check">
              <input
                type="checkbox"
                checked={choice.hidden === true}
                indeterminate={choice.hidden === null}
                disabled={store.busy || !store.attributesSupported}
                onchange={(e) => (store.attributeChoice.hidden = e.currentTarget.checked)}
              />
              <Mnemonic label={t('props.hiddenBox')} />
            </label>
          </div>
          {#if store.attributesApplied > 0 && store.attributeErrors.length === 0}
            <p class="dim" role="status">
              {t('props.applied', { count: store.attributesApplied })}
            </p>
          {/if}
        {:else}
          <p class="dim">{t('props.review')}</p>
          <ul class="plan">
            {#each store.attributePlan as row (row.path)}
              <li>
                <span class="mono path">{row.path}</span>
                {#if row.error}
                  <span class="error">{t('props.skipped', { error: row.error })}</span>
                {:else if row.changes.length === 0}
                  <span class="dim">{t('props.noChange')}</span>
                {:else}
                  <span>{row.changes.join('; ')}</span>
                {/if}
              </li>
            {/each}
          </ul>
        {/if}
      {/if}
      {#if store.attributeErrors.length > 0}
        <ul class="plan" role="alert">
          {#each store.attributeErrors as failure (failure)}
            <li class="error">{failure}</li>
          {/each}
        </ul>
      {/if}
      <div class="actions">
        {#if store.attributeStage === 'preview'}
          <button class="ghost" onclick={() => store.backToEdit()} disabled={store.busy}>
            <Mnemonic label={t('props.back')} />
          </button>
          <button
            class="primary"
            onclick={() => void store.applyAttributes()}
            disabled={store.busy || !store.attributesSupported || !store.hasAttributeChanges}
          >
            <Mnemonic label={t('props.apply')} />
          </button>
        {:else}
          <button class="ghost" onclick={() => store.close()} disabled={store.busy}
            >{t('common.close')}</button
          >
          <button
            class="primary"
            onclick={() => store.reviewAttributes()}
            disabled={store.busy || !store.attributesSupported || !store.hasAttributeChanges}
          >
            <Mnemonic label={t('props.reviewButton')} />
          </button>
        {/if}
      </div>
    {:else if d.kind === 'occupied'}
      <h2>{t('props.occupiedTitle')}</h2>
      {#if store.loading}
        <p class="dim" role="status">
          {t(store.cancelling ? 'props.cancelling' : 'props.calculating', {
            count: d.paths.length,
          })}
        </p>
        {#if store.progress}
          <p class="mono dim">
            {t('props.progress', {
              files: store.progress.files.toLocaleString(),
              dirs: store.progress.dirs.toLocaleString(),
              size: formatSize(store.progress.logicalBytes),
            })}
          </p>
        {/if}
      {:else if store.occupied}
        {#if store.occupied.cancelled}
          <div class="notice" role="status">
            <strong>{t('props.cancelledTitle')}</strong>
            <p>{t('props.cancelledBody')}</p>
          </div>
        {/if}
        <dl class="grid">
          <dt>{t('props.files')}</dt>
          <dd class="mono">{store.occupied.files.toLocaleString()}</dd>
          <dt>{t('props.folders')}</dt>
          <dd class="mono">{store.occupied.dirs.toLocaleString()}</dd>
          <dt>{t('props.symlinks')}</dt>
          <dd class="mono">{store.occupied.symlinks.toLocaleString()}</dd>
          <dt>{t('props.size')}</dt>
          <dd>
            {formatSize(store.occupied.logicalBytes)} ({t('props.bytes', {
              value: store.occupied.logicalBytes.toLocaleString(),
            })})
          </dd>
          <dt>{t('props.occupiedOnDisk')}</dt>
          <dd>
            {#if store.occupied.allocatedSupported}
              {formatSize(store.occupied.allocatedBytes)} ({t('props.bytes', {
                value: store.occupied.allocatedBytes.toLocaleString(),
              })})
            {:else}
              {formatSize(store.occupied.logicalBytes)}<span class="dim">
                {t('props.logical')}</span
              >
            {/if}
          </dd>
        </dl>
        {#if store.occupied.failed.length > 0}
          <p class="error">
            {t('props.failed', { count: store.occupied.failed.length })}
            {store.occupied.failed[0].path}
            {#if store.occupied.failed.length > 1}<span class="dim">
                {t('props.more', { count: store.occupied.failed.length - 1 })}</span
              >{/if}
          </p>
        {/if}
      {/if}
      <div class="actions">
        {#if store.loading}
          <button class="ghost" onclick={() => store.cancelOccupied()} disabled={store.cancelling}>
            {t('common.cancel')}
          </button>
        {:else}
          <button class="ghost" onclick={() => store.close()}>{t('common.close')}</button>
        {/if}
      </div>
    {:else if d.kind === 'volume'}
      <h2>{t('props.volumeTitle')}</h2>
      {#if store.loading}
        <p class="dim">{t('props.readingVolume')}</p>
      {:else if store.volume}
        <dl class="grid">
          <dt>{t('props.drive')}</dt>
          <dd class="mono">{store.volume.root}</dd>
          <dt>{t('props.label')}</dt>
          <dd>{store.volume.label === '' ? t('props.noLabel') : store.volume.label}</dd>
          <dt>{t('props.filesystem')}</dt>
          <dd>{store.volume.fsName || '—'}</dd>
          <dt>{t('props.capacity')}</dt>
          <dd>{formatSize(store.volume.totalBytes)}</dd>
          <dt>{t('props.free')}</dt>
          <dd>{formatSize(store.volume.freeBytes)}</dd>
        </dl>
        <p class="dim">{t('props.renameUnsupported')}</p>
      {/if}
      <div class="actions">
        <button class="ghost" onclick={() => store.close()}>{t('common.close')}</button>
      </div>
    {:else if d.kind === 'system' && sys}
      <h2>{t('props.systemTitle')}</h2>
      <dl class="grid">
        {#if store.host}
          <dt>{t('props.os')}</dt>
          <dd>{store.host.os} ({store.host.family})</dd>
          <dt>{t('props.arch')}</dt>
          <dd>{store.host.arch}</dd>
          {#if store.host.hostName}
            <dt>{t('props.computer')}</dt>
            <dd>{store.host.hostName}</dd>
          {/if}
        {/if}
        <dt>{t('props.platform')}</dt>
        <dd>{sys.platform || '—'}</dd>
        <dt>{t('props.language')}</dt>
        <dd>{sys.language}</dd>
        <dt>{t('props.cpu')}</dt>
        <dd class="mono">{sys.cpuThreads}</dd>
        {#if sys.memoryGB !== null}
          <dt>{t('props.memory')}</dt>
          <dd class="mono">{sys.memoryGB} GB</dd>
        {/if}
        <dt>{t('props.screen')}</dt>
        <dd class="mono">{sys.screen || '—'}</dd>
        <dt>{t('props.userAgent')}</dt>
        <dd class="mono ua">{sys.userAgent}</dd>
      </dl>
      <p class="dim">{t('props.osNote')}</p>
      <div class="actions">
        <button class="ghost" onclick={() => store.close()}>{t('common.close')}</button>
      </div>
    {/if}
    {#if store.error && notSupported}
      <div class="notice" role="status">
        <strong>{t('props.unsupportedTitle')}</strong>
        <p>{store.error}</p>
      </div>
    {:else if store.error}
      <p class="error" role="alert">{store.error}</p>
    {/if}
  </div>
{/if}

<style>
  .scrim {
    position: fixed;
    inset: 0;
    background: var(--scrim);
    z-index: 60;
    animation: fmFade 140ms ease-out;
  }
  .modal {
    position: fixed;
    left: 50%;
    top: 20%;
    transform: translateX(-50%);
    width: min(520px, 94vw);
    padding: 18px;
    border-radius: calc(var(--rl) + 2px);
    background: var(--elev);
    box-shadow: var(--shadow);
    z-index: 61;
    display: flex;
    flex-direction: column;
    gap: 10px;
    animation: fmUp 160ms cubic-bezier(0.2, 0.7, 0.2, 1);
  }
  h2 {
    margin: 0;
    font-size: calc(14px + var(--uiStep, 0px));
    font-weight: 600;
  }
  p {
    margin: 0;
    font-size: calc(12.5px + var(--uiStep, 0px));
    color: var(--text2);
  }
  .path {
    font-size: calc(11px + var(--uiStep, 0px));
    color: var(--text3);
    word-break: break-all;
  }
  .mono {
    font-family: 'Geist Mono', monospace;
    font-size: calc(11.5px + var(--uiStep, 0px));
  }
  .grid {
    margin: 0;
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px 16px;
    font-size: calc(12.5px + var(--uiStep, 0px));
  }
  dt {
    color: var(--text3);
  }
  dd {
    margin: 0;
    color: var(--text);
    word-break: break-word;
  }
  .ua {
    font-size: calc(10.5px + var(--uiStep, 0px));
    color: var(--text3);
  }
  .attrs {
    display: flex;
    gap: 16px;
  }
  .check {
    display: flex;
    gap: 6px;
    align-items: center;
    font-size: calc(12px + var(--uiStep, 0px));
    color: var(--text2);
  }
  .dim {
    color: var(--text3);
  }
  .notice {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 8px 10px;
    border-radius: var(--r);
    background: var(--hover2);
    font-size: calc(12.5px + var(--uiStep, 0px));
    color: var(--text2);
  }
  .plan {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-height: 220px;
    overflow: auto;
    font-size: calc(12px + var(--uiStep, 0px));
  }
  .plan li {
    display: flex;
    flex-direction: column;
  }
  .error {
    color: var(--red);
    font-size: calc(12px + var(--uiStep, 0px));
    word-break: break-word;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 4px;
  }
  button {
    height: 28px;
    padding: 0 14px;
    border: 0;
    border-radius: var(--r);
    font-size: calc(12.5px + var(--uiStep, 0px));
    cursor: default;
  }
  .ghost {
    background: transparent;
    color: var(--text2);
  }
  .ghost:hover {
    background: var(--hover2);
    color: var(--text);
  }
  .primary {
    background: var(--accent);
    color: #fff;
    font-weight: 600;
  }
  button:disabled {
    opacity: 0.5;
  }
</style>
