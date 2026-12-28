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

export function getFileManagerLabel(): string {
  if (typeof navigator === 'undefined') return 'Files';
  const ua = `${navigator.platform ?? ''} ${navigator.userAgent ?? ''}`.toLowerCase();
  if (ua.includes('mac')) return 'Finder';
  if (ua.includes('win')) return 'Explorer';
  return 'Files';
}

export function statusLabel(status: AlbumSyncStatus): string {
  switch (status) {
    case 'synced':
      return 'Synced';
    case 'local_ahead':
      return 'Local edits';
    case 'cloud_ahead':
      return 'Cloud edits';
    case 'conflict':
      return 'Conflict';
    case 'local_only':
      return 'Local only';
    case 'cloud_only':
      return 'Cloud only';
    case 'cloud_unreachable':
      return 'Cloud offline';
  }
}

export function formatTimestampShort(ms?: number): string {
  if (!ms || ms <= 0) return '—';
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) return '—';
  return d.toLocaleString('en-GB', {
    month: 'short',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  });
}

export function formatRelativeTimeDiff(localMs?: number, cloudMs?: number): string {
  if (!localMs || !cloudMs) return '';
  const diffSec = Math.abs(localMs - cloudMs) / 1000;
  if (diffSec < 3) return 'Same time';
  const side = localMs > cloudMs ? 'Local' : 'Cloud';
  if (diffSec < 60) return `${side} ${Math.round(diffSec)}s newer`;
  if (diffSec < 3600) return `${side} ${Math.round(diffSec / 60)}m newer`;
  if (diffSec < 86400) return `${side} ${(diffSec / 3600).toFixed(1).replace(/\.0$/, '')}h newer`;
  return `${side} ${Math.round(diffSec / 86400)}d newer`;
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

export function formatSpeed(bps?: number): string {
  if (!bps || bps <= 0) return '';
  return `${formatBytes(bps)}/s`;
}

export function formatDuration(seconds?: number): string {
  if (seconds === undefined || seconds === null || Number.isNaN(seconds) || seconds < 0) {
    return '';
  }
  const total = Math.floor(seconds);
  if (total < 60) return `${total}s`;
  const hrs = Math.floor(total / 3600);
  const mins = Math.floor((total % 3600) / 60);
  const secs = total % 60;
  if (hrs > 0) {
    return `${hrs}h ${String(mins).padStart(2, '0')}m`;
  }
  return `${mins}m ${String(secs).padStart(2, '0')}s`;
}

export function formatEta(seconds?: number): string {
  if (seconds === undefined || seconds === null || Number.isNaN(seconds) || seconds < 0) {
    return '';
  }
  if (seconds < 1) return '<1s left';
  return `~${formatDuration(seconds)} left`;
}

export function formatTimeShort(iso?: string): string {
  if (!iso) return '';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '';
  return d.toLocaleTimeString('en-GB', {
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
  });
}
