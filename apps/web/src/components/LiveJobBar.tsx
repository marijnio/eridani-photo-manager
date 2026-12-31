import { useEffect, useRef, useState } from 'react';
import {
  AlertTriangle,
  Camera,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  CloudDownload,
  CloudUpload,
  Download,
  HardDrive,
  Send,
  Sparkles,
  X,
} from 'lucide-react';
import { LiveJobState } from '@eridani/shared';
import { formatBytes, formatDuration, formatEta, formatSpeed, formatTimeShort } from '../utils/format';

interface LiveJobBarProps {
  jobs: LiveJobState[];
  onCancel: (jobId: string) => void;
  onDismiss: (jobId: string) => void;
}

const STORAGE_KEY = 'eridani.jobLogExpanded';

const KIND_LABELS: Record<string, string> = {
  sync_push: 'Sync to Cloud',
  sync_pull: 'Pull to Local',
  sync_offload: 'Offload Local',
  ingest: 'Camera Ingest',
  publish: 'Publish',
  export: 'Quick Export',
  render_previews: 'Render Edits',
};

const PHASE_LABELS: Record<string, string> = {
  scanning: 'Calculating plan',
  transferring: 'Transferring',
  verifying: 'Verifying checksums',
  rendering: 'Rendering',
  removing: 'Removing local copy',
  finalizing: 'Finalizing',
};

function renderKindIcon(kind: string, status: string) {
  if (status === 'completed') return <CheckCircle2 size={15} color="var(--status-synced)" />;
  if (status === 'failed') return <AlertTriangle size={15} color="var(--status-danger)" />;
  switch (kind) {
    case 'sync_push':
      return <CloudUpload size={15} color="var(--accent)" />;
    case 'sync_pull':
      return <CloudDownload size={15} color="var(--accent)" />;
    case 'sync_offload':
      return <HardDrive size={15} color="var(--accent)" />;
    case 'ingest':
      return <Camera size={15} color="var(--accent)" />;
    case 'publish':
      return <Send size={15} color="var(--accent)" />;
    case 'export':
      return <Download size={15} color="var(--accent)" />;
    case 'render_previews':
      return <Sparkles size={15} color="var(--accent)" />;
    default:
      return <CloudUpload size={15} color="var(--accent)" />;
  }
}

function readDefaultExpanded(): boolean {
  try {
    return window.localStorage.getItem(STORAGE_KEY) === 'true';
  } catch {
    return false;
  }
}

interface JobCardProps {
  job: LiveJobState;
  defaultExpanded: boolean;
  onDefaultExpandedChange: (next: boolean) => void;
  onCancel: (jobId: string) => void;
  onDismiss: (jobId: string) => void;
}

function LiveJobCard({
  job,
  defaultExpanded,
  onDefaultExpandedChange,
  onCancel,
  onDismiss,
}: JobCardProps) {
  const [expanded, setExpanded] = useState<boolean>(defaultExpanded);
  const logListRef = useRef<HTMLDivElement>(null);
  const autoScrollRef = useRef<boolean>(true);

  const isRunning = job.status === 'running';
  const isCompleted = job.status === 'completed';
  const isFailed = job.status === 'failed';
  const pct = Math.max(0, Math.min(100, job.percent));
  const isIndeterminate = isRunning && Boolean(job.indeterminate);
  const label = KIND_LABELS[job.kind] ?? job.kind;
  const albumTitle = job.albumId?.split('/').pop();
  const phaseLabel = job.phase ? PHASE_LABELS[job.phase] ?? job.phase : undefined;

  // Auto-dismiss completed jobs after 15s unless expanded or failed
  useEffect(() => {
    if (!isCompleted || expanded) return;
    const elapsedSinceFinish = job.finishedAt ? Date.now() - job.finishedAt : 0;
    const remaining = Math.max(0, 15000 - elapsedSinceFinish);
    const timer = setTimeout(() => onDismiss(job.jobId), remaining);
    return () => clearTimeout(timer);
  }, [isCompleted, expanded, job.finishedAt, job.jobId, onDismiss]);

  // Auto-scroll verbose log feed to newest entry unless user scrolled up
  useEffect(() => {
    if (!expanded || !autoScrollRef.current) return;
    const el = logListRef.current;
    if (el) {
      el.scrollTop = el.scrollHeight;
    }
  }, [expanded, job.logs.length]);

  const handleToggleDetails = () => {
    const next = !expanded;
    setExpanded(next);
    onDefaultExpandedChange(next);
  };

  const handleLogScroll = () => {
    const el = logListRef.current;
    if (!el) return;
    autoScrollRef.current = el.scrollHeight - el.scrollTop - el.clientHeight < 28;
  };

  const speedText = formatSpeed(job.speedBps);
  const avgSpeedText = formatSpeed(job.averageSpeedBps);
  const etaText = formatEta(job.etaSeconds);
  const elapsedText =
    job.elapsedSeconds !== undefined && job.elapsedSeconds >= 0
      ? `Elapsed ${formatDuration(job.elapsedSeconds)}`
      : '';
  const durationText =
    job.durationMs !== undefined ? formatDuration(job.durationMs / 1000) : '';

  const curFilePct =
    job.currentFilePercent !== undefined
      ? Math.max(0, Math.min(100, job.currentFilePercent))
      : undefined;

  return (
    <div
      className={`live-job-card ${isCompleted ? 'is-completed' : ''} ${
        isFailed ? 'is-failed' : ''
      }`}
    >
      <div className="live-job-header">
        <div className="live-job-meta">
          {renderKindIcon(job.kind, job.status)}
          <span className="live-job-kind">{label}</span>
          {albumTitle && <span className="live-job-album">{albumTitle}</span>}
          {isRunning && phaseLabel && (
            <span className="live-job-phase-pill">{phaseLabel}</span>
          )}
          {isCompleted && <span className="live-job-phase-pill done">Completed</span>}
          {isFailed && <span className="live-job-phase-pill error">Failed</span>}
        </div>

        <div className="live-job-actions">
          <button
            className="btn btn-ghost btn-sm"
            onClick={handleToggleDetails}
            aria-expanded={expanded}
          >
            {expanded ? <ChevronUp size={13} /> : <ChevronDown size={13} />}
            Details ({job.logs.length})
          </button>

          {isRunning ? (
            <button
              className="btn btn-ghost btn-sm"
              title="Cancel job"
              onClick={() => onCancel(job.jobId)}
            >
              <X size={13} />
              Cancel
            </button>
          ) : (
            <button
              className="btn btn-ghost btn-sm"
              title="Dismiss"
              onClick={() => onDismiss(job.jobId)}
            >
              <X size={13} />
              Dismiss
            </button>
          )}
        </div>
      </div>

      <div className="live-job-track-full">
        <div
          className={`live-job-fill ${isIndeterminate ? 'indeterminate' : ''} ${
            isCompleted ? 'completed' : ''
          } ${isFailed ? 'failed' : ''}`}
          style={!isIndeterminate ? { width: `${pct}%` } : undefined}
        />
      </div>

      <div className="live-job-telemetry">
        {isRunning ? (
          <>
            <div className="live-job-stats mono">
              <span className="live-job-pct-strong">
                {isIndeterminate ? '…' : `${pct}%`}
              </span>
              {job.total > 0 && (
                <span>
                  {job.completed} / {job.total} files
                </span>
              )}
              {job.bytesTotal && job.bytesTotal > 0 ? (
                <span>
                  {formatBytes(job.bytesTransferred ?? 0)} / {formatBytes(job.bytesTotal)}
                </span>
              ) : job.bytesTransferred && job.bytesTransferred > 0 ? (
                <span>{formatBytes(job.bytesTransferred)}</span>
              ) : null}
              {speedText && <span className="live-job-speed">{speedText}</span>}
              {etaText && <span>{etaText}</span>}
              {elapsedText && <span className="live-job-muted">{elapsedText}</span>}
              {!job.total && !job.bytesTotal && (
                <span className="live-job-msg-inline">{job.message}</span>
              )}
            </div>
            {job.currentFile && (
              <div className="live-job-current mono" title={job.currentFile}>
                <span className="live-job-current-name">{job.currentFile}</span>
                {curFilePct !== undefined && (
                  <span className="live-job-current-pct">({curFilePct}%)</span>
                )}
              </div>
            )}
          </>
        ) : (
          <div className="live-job-stats mono">
            <span className="live-job-msg-inline">{job.message}</span>
            {job.bytesTransferred && job.bytesTransferred > 0 ? (
              <span>{formatBytes(job.bytesTransferred)}</span>
            ) : null}
            {avgSpeedText && <span className="live-job-speed">avg {avgSpeedText}</span>}
            {durationText && <span className="live-job-muted">{durationText}</span>}
          </div>
        )}
      </div>

      {expanded && (
        <div className="live-job-drawer">
          {isRunning && job.currentFile && (
            <div className="live-job-active-file">
              <div className="live-job-active-top mono">
                <span className="live-job-active-label">ACTIVE</span>
                <span className="live-job-active-path" title={job.currentFile}>
                  {job.currentFile}
                </span>
                <span className="live-job-active-meta">
                  {job.currentFileTotal && job.currentFileTotal > 0
                    ? `${formatBytes(job.currentFileBytes ?? 0)} / ${formatBytes(job.currentFileTotal)}`
                    : job.currentFileBytes && job.currentFileBytes > 0
                      ? formatBytes(job.currentFileBytes)
                      : ''}
                  {curFilePct !== undefined ? ` · ${curFilePct}%` : ''}
                  {speedText ? ` · ${speedText}` : ''}
                </span>
              </div>
              <div className="live-job-subtrack">
                <div
                  className="live-job-subfill"
                  style={{ width: `${curFilePct ?? 0}%` }}
                />
              </div>
            </div>
          )}

          <div
            className="live-job-log-list mono"
            ref={logListRef}
            onScroll={handleLogScroll}
          >
            {job.logs.length === 0 ? (
              <div className="live-job-log-empty">Waiting for transfer details…</div>
            ) : (
              job.logs.map((entry, idx) => (
                <div
                  key={`${entry.timestamp}-${idx}`}
                  className={`live-job-log-row is-${entry.status}`}
                >
                  <span className="live-job-log-time">
                    {formatTimeShort(entry.timestamp)}
                  </span>
                  <span className={`live-job-log-action act-${entry.action}`}>
                    {entry.action.toUpperCase()}
                  </span>
                  <span className="live-job-log-detail" title={entry.path ?? entry.detail}>
                    {entry.path ?? entry.detail}
                  </span>
                  <span className="live-job-log-meta">
                    {entry.sizeBytes && entry.sizeBytes > 0
                      ? formatBytes(entry.sizeBytes)
                      : ''}
                    {entry.speedBps && entry.speedBps > 0
                      ? ` · ${formatSpeed(entry.speedBps)}`
                      : ''}
                  </span>
                </div>
              ))
            )}
          </div>
        </div>
      )}
    </div>
  );
}

export function LiveJobBar({ jobs, onCancel, onDismiss }: LiveJobBarProps) {
  const [defaultExpanded, setDefaultExpanded] = useState<boolean>(readDefaultExpanded);

  const handleDefaultExpandedChange = (next: boolean) => {
    setDefaultExpanded(next);
    try {
      window.localStorage.setItem(STORAGE_KEY, String(next));
    } catch {
      // ignore storage errors
    }
  };

  if (jobs.length === 0) return null;

  return (
    <div className="live-job-bar" role="status" aria-live="polite">
      {jobs.map((job) => (
        <LiveJobCard
          key={job.jobId}
          job={job}
          defaultExpanded={defaultExpanded}
          onDefaultExpandedChange={handleDefaultExpandedChange}
          onCancel={onCancel}
          onDismiss={onDismiss}
        />
      ))}
    </div>
  );
}
