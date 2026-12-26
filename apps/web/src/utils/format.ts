import { AlbumSyncStatus } from '@eridani/shared';

export function formatBytes(bytes: number): string {
  if (!bytes || bytes <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let val = bytes;
  let idx = 0;
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024;
    idx++;
  }
  return `${val >= 10 || idx === 0 ? val.toFixed(0) : val.toFixed(1)} ${units[idx]}`;
}

export function statusLabel(status: AlbumSyncStatus): string {
  switch (status) {
    case 'synced':
      return 'Synced';
    case 'out_of_sync':
      return 'Edits pending';
    case 'local_only':
      return 'Local only';
    case 'nas_only':
      return 'NAS only';
    case 'nas_unreachable':
      return 'NAS offline';
  }
}

export function formatShortDate(iso?: string): string {
  if (!iso) return '—';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleDateString('en-GB', {
    year: 'numeric',
    month: 'short',
    day: 'numeric',
  });
}
