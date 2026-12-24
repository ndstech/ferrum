/** Pure display helpers for the sidebar Drives section (FER-496). */
import { formatSize } from './format';
import type { DriveInfo } from './ipc/drives';
import { t, type MessageKey } from './i18n/index.svelte';

const TYPE_NAMES: Record<string, MessageKey> = {
  fixed: 'drives.type.fixed',
  removable: 'drives.type.removable',
  network: 'drives.type.network',
  optical: 'drives.type.optical',
  ramdisk: 'drives.type.ramdisk',
  unknown: 'drives.type.unknown',
};

function typeName(type: string): string {
  return t(TYPE_NAMES[type] ?? TYPE_NAMES.unknown);
}

/** `C:` from `C:\`; UNC-style roots fall back to the trimmed path. */
export function driveLetter(path: string): string {
  return /^[A-Za-z]:/.test(path) ? path.slice(0, 2).toUpperCase() : path.replace(/[\\/]+$/, '');
}

/** "System (C:)", or "Local Disk (C:)" when the volume has no label. */
export function driveLabel(d: DriveInfo): string {
  const name = d.label.trim() || typeName(d.driveType);
  return `${name} (${driveLetter(d.path)})`;
}

export type DriveIconName = 'drive' | 'usb' | 'net' | 'disk';

export function driveIcon(d: DriveInfo): DriveIconName {
  switch (d.driveType) {
    case 'removable':
      return 'usb';
    case 'network':
      return 'net';
    case 'optical':
      return 'disk';
    default:
      return 'drive';
  }
}

/** Used share 0..100 for the usage bar; 0 when the size is unknown. */
export function usedPercent(d: DriveInfo): number {
  if (d.status !== 'ok' || d.totalBytes <= 0) return 0;
  return Math.max(0, Math.min(100, (1 - d.freeBytes / d.totalBytes) * 100));
}

/** Second line under the label (same size format as the pane status bar). */
export function driveStatusText(d: DriveInfo): string {
  if (d.status === 'noMedia') return t('drives.noMedia');
  if (d.status === 'unavailable') return t('drives.unavailable');
  return t('status.freeOf', { free: formatSize(d.freeBytes), total: formatSize(d.totalBytes) });
}

/** Tooltip: path, label, file system, serial, sizes. */
export function driveTooltip(d: DriveInfo): string {
  const lines = [d.path];
  if (d.label.trim()) lines.push(t('drives.tip.label', { value: d.label.trim() }));
  lines.push(t('drives.tip.type', { value: typeName(d.driveType) }));
  if (d.fsName) lines.push(t('drives.tip.fs', { value: d.fsName }));
  if (d.serial) lines.push(t('drives.tip.serial', { value: d.serial }));
  lines.push(driveStatusText(d));
  return lines.join('\n');
}
