import { X } from 'lucide-react';
import { LiveJobState } from '@eridani/shared';

interface LiveJobBarProps {
  jobs: LiveJobState[];
  onCancel: (jobId: string) => void;
}

const KIND_LABELS: Record<string, string> = {
  sync_push: 'Sync to NAS',
  sync_pull: 'Pull to Mac',
  ingest: 'Camera Ingest',
  publish: 'Publish',
};

export function LiveJobBar({ jobs, onCancel }: LiveJobBarProps) {
  if (jobs.length === 0) return null;

  return (
    <div className="live-job-bar" role="status" aria-live="polite">
      {jobs.map((job) => {
        const label = KIND_LABELS[job.kind] ?? job.kind;
        const pct = Math.max(0, Math.min(100, job.percent));
        return (
          <div key={job.jobId} className="live-job-item">
            <div className="live-job-meta">
              <span className="live-job-kind">{label}</span>
              <span className="live-job-msg">{job.message}</span>
              {job.currentFile && (
                <span className="mono live-job-file" title={job.currentFile}>
                  {job.currentFile}
                </span>
              )}
            </div>
            <div className="live-job-right">
              <div className="live-job-track">
                <div
                  className={`live-job-fill ${pct === 0 ? 'indeterminate' : ''}`}
                  style={pct > 0 ? { width: `${pct}%` } : undefined}
                />
              </div>
              <span className="mono live-job-pct">{pct > 0 ? `${pct}%` : '…'}</span>
              <button
                className="btn btn-ghost btn-sm"
                title="Cancel job"
                onClick={() => onCancel(job.jobId)}
              >
                <X size={13} />
                Cancel
              </button>
            </div>
          </div>
        );
      })}
    </div>
  );
}
