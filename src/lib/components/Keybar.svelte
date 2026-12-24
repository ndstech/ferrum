<script lang="ts">
  import { getAction, isEnabled, runAction, shortcutBlockedByModal, type Action } from '../actions';
  import { t, type MessageKey } from '../i18n/index.svelte';

  const keys: { key: string; id: string; label: MessageKey }[] = [
    { key: 'F2', id: 'file.rename', label: 'keybar.rename' },
    { key: 'F5', id: 'file.copy', label: 'keybar.copy' },
    { key: 'F6', id: 'file.move', label: 'keybar.move' },
    { key: 'F7', id: 'file.mkdir', label: 'keybar.mkdir' },
    { key: 'F8', id: 'file.delete', label: 'keybar.delete' },
  ];

  function choose(e: MouseEvent, id: string): Action | undefined {
    return getAction(id === 'file.delete' && e.shiftKey ? 'file.delete.permanent' : id);
  }
</script>

<footer class="keybar">
  {#each keys as item (item.id)}
    {@const action = getAction(item.id)}
    <button
      class="key"
      title={action
        ? isEnabled(action)
          ? t(item.label)
          : (action.disabledReason ?? t('common.unavailable'))
        : t('common.unavailable')}
      aria-label={`${item.key} ${t(item.label)}`}
      disabled={!action || !isEnabled(action)}
      onclick={(e) => {
        const chosen = choose(e, item.id);
        if (chosen && !shortcutBlockedByModal(chosen)) runAction(chosen);
      }}
    >
      <span class="mono kbd">{item.key}</span>{t(item.label)}
    </button>
  {/each}
  <div class="spacer"></div>
  <div class="hints">
    <span><span class="mono kbd">Ctrl</span>K {t('keybar.commands')}</span>
  </div>
</footer>

<style>
  .keybar {
    height: 30px;
    flex: none;
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 0 6px;
    background: var(--win);
    border-top: 1px solid var(--line);
    overflow: hidden;
  }
  .key {
    height: 22px;
    flex: none;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 8px 0 4px;
    border: 0;
    border-radius: var(--r);
    background: transparent;
    font-size: calc(12px + var(--uiStep, 0px));
    color: var(--text2);
    white-space: nowrap;
    cursor: default;
  }
  .key:hover {
    background: var(--hover2);
    color: var(--text);
  }
  .kbd {
    font-size: calc(10.5px + var(--uiStep, 0px));
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--kbd);
    color: var(--text3);
  }
  .spacer {
    flex: 1;
  }
  .hints {
    display: flex;
    align-items: center;
    gap: 14px;
    padding-right: 6px;
    font-size: calc(11.5px + var(--uiStep, 0px));
    color: var(--text3);
    white-space: nowrap;
    min-width: 0;
    overflow: hidden;
  }
  .hints span {
    display: flex;
    align-items: center;
    gap: 6px;
  }
</style>
