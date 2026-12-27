import { useEffect, useState } from 'react';
import { CheckCircle2, FolderOpen, Plug, Save, Sparkles, XCircle } from 'lucide-react';
import { AppConfig, NasConnectionStatus, SandboxStatus } from '@eridani/shared';
import { api } from '../api/client';
import { isDesktopApp, pickNativeDirectory, pickNativeFile } from '../api/desktop';

interface SettingsViewProps {
  config: AppConfig | null;
  sandbox: SandboxStatus | null;
  onConfigSaved: (next: AppConfig) => void;
  onLaunchSandbox: () => Promise<void>;
  launchingSandbox: boolean;
  onNotify: (msg: string, kind?: 'success' | 'error') => void;
}

export function SettingsView({
  config,
  sandbox,
  onConfigSaved,
  onLaunchSandbox,
  launchingSandbox,
  onNotify,
}: SettingsViewProps) {
  const [form, setForm] = useState<AppConfig | null>(config);
  const [extraPathsText, setExtraPathsText] = useState('');
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<NasConnectionStatus | null>(null);

  useEffect(() => {
    if (config) {
      setForm(config);
      setExtraPathsText(config.extraDevicePaths.join('\n'));
    }
  }, [config]);

  if (!form) return null;

  const handleSave = async () => {
    setSaving(true);
    try {
      const extraDevicePaths = extraPathsText
        .split('\n')
        .map((s) => s.trim())
        .filter(Boolean);
      const { config: saved } = await api.updateConfig({
        ...form,
        extraDevicePaths,
      });
      onConfigSaved(saved);
      onNotify('Configuration saved.', 'success');
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'Failed to save config', 'error');
    } finally {
      setSaving(false);
    }
  };

  const handleTestNas = async () => {
    setTesting(true);
    try {
      // Save current fields first so the test checks what the user entered
      await handleSave();
      const res = await api.testNas();
      setTestResult(res);
    } catch (err) {
      onNotify(err instanceof Error ? err.message : 'NAS test failed', 'error');
    } finally {
      setTesting(false);
    }
  };

  return (
    <div className="settings-grid">
      <section className="panel-card">
        <h2>Mac Active Archive</h2>
        <div className="field">
          <label htmlFor="cfg-local-root">Local Archive Root Path</label>
          <div style={{ display: 'flex', gap: 8 }}>
            <input
              id="cfg-local-root"
              className="input mono"
              style={{ flex: 1 }}
              value={form.localRoot}
              onChange={(e) => setForm({ ...form, localRoot: e.target.value, sandboxActive: false })}
            />
            {isDesktopApp() && (
              <button
                type="button"
                className="btn btn-sm"
                onClick={async () => {
                  const chosen = await pickNativeDirectory(form.localRoot);
                  if (chosen) setForm({ ...form, localRoot: chosen, sandboxActive: false });
                }}
              >
                <FolderOpen size={14} />
                Browse…
              </button>
            )}
          </div>
          <span className="field-hint">
            Expects <span className="mono">Work/</span>, <span className="mono">Personal/</span>,
            and <span className="mono">Analog/</span> → <span className="mono">YYYY/</span> →{' '}
            <span className="mono">YYYYMMDD Album</span>.
          </span>
        </div>

        <div className="field">
          <label htmlFor="cfg-rapidraw">RapidRAW App Path (macOS / Linux / Windows)</label>
          <div style={{ display: 'flex', gap: 8 }}>
            <input
              id="cfg-rapidraw"
              className="input mono"
              style={{ flex: 1 }}
              value={form.rapidRawAppPath}
              onChange={(e) => setForm({ ...form, rapidRawAppPath: e.target.value })}
            />
            {isDesktopApp() && (
              <button
                type="button"
                className="btn btn-sm"
                onClick={async () => {
                  const chosen = await pickNativeFile(form.rapidRawAppPath);
                  if (chosen) setForm({ ...form, rapidRawAppPath: chosen });
                }}
              >
                <FolderOpen size={14} />
                Browse…
              </button>
            )}
          </div>
        </div>
      </section>

      <section className="panel-card">
        <h2>Synology NAS Connection</h2>
        <div className="segmented" style={{ alignSelf: 'flex-start' }}>
          <button
            className={form.nasMode === 'ssh' ? 'active' : ''}
            onClick={() => setForm({ ...form, nasMode: 'ssh', sandboxActive: false })}
          >
            SSH + rsync (Recommended)
          </button>
          <button
            className={form.nasMode === 'local' ? 'active' : ''}
            onClick={() => setForm({ ...form, nasMode: 'local' })}
          >
            Local / Mounted Share
          </button>
        </div>

        {form.nasMode === 'ssh' ? (
          <>
            <div className="field-row">
              <div className="field">
                <label htmlFor="cfg-ssh-host">Synology Hostname or IP</label>
                <input
                  id="cfg-ssh-host"
                  className="input mono"
                  placeholder="192.168.1.50 or nas.local"
                  value={form.nasSshHost}
                  onChange={(e) => setForm({ ...form, nasSshHost: e.target.value })}
                />
              </div>
              <div className="field">
                <label htmlFor="cfg-ssh-port">SSH Port</label>
                <input
                  id="cfg-ssh-port"
                  type="number"
                  className="input mono"
                  value={form.nasSshPort}
                  onChange={(e) => setForm({ ...form, nasSshPort: Number(e.target.value) || 22 })}
                />
              </div>
            </div>

            <div className="field-row">
              <div className="field">
                <label htmlFor="cfg-ssh-user">SSH Username</label>
                <input
                  id="cfg-ssh-user"
                  className="input mono"
                  placeholder="marijn"
                  value={form.nasSshUser}
                  onChange={(e) => setForm({ ...form, nasSshUser: e.target.value })}
                />
              </div>
              <div className="field">
                <label htmlFor="cfg-ssh-key">SSH Private Key Path</label>
                <input
                  id="cfg-ssh-key"
                  className="input mono"
                  value={form.nasSshKeyPath}
                  onChange={(e) => setForm({ ...form, nasSshKeyPath: e.target.value })}
                />
              </div>
            </div>

            <div className="field">
              <label htmlFor="cfg-remote-path">Remote Master Archive Path</label>
              <input
                id="cfg-remote-path"
                className="input mono"
                placeholder="/volume1/PhotoArchive"
                value={form.nasRemotePath}
                onChange={(e) => setForm({ ...form, nasRemotePath: e.target.value })}
              />
            </div>

            <div className="field">
              <label htmlFor="cfg-photos-path">Synology Photos Published Target</label>
              <input
                id="cfg-photos-path"
                className="input mono"
                placeholder="/volume1/photo/Published"
                value={form.synologyPhotosRemotePath}
                onChange={(e) => setForm({ ...form, synologyPhotosRemotePath: e.target.value })}
              />
            </div>
          </>
        ) : (
          <>
            <div className="field">
              <label htmlFor="cfg-nas-local">Mounted NAS / Local Archive Path</label>
              <div style={{ display: 'flex', gap: 8 }}>
                <input
                  id="cfg-nas-local"
                  className="input mono"
                  style={{ flex: 1 }}
                  placeholder="/Volumes/PhotoArchive"
                  value={form.nasLocalPath}
                  onChange={(e) => setForm({ ...form, nasLocalPath: e.target.value })}
                />
                {isDesktopApp() && (
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={async () => {
                      const chosen = await pickNativeDirectory(form.nasLocalPath);
                      if (chosen) setForm({ ...form, nasLocalPath: chosen });
                    }}
                  >
                    <FolderOpen size={14} />
                    Browse…
                  </button>
                )}
              </div>
            </div>

            <div className="field">
              <label htmlFor="cfg-photos-local">Synology Photos Published Path (Local / Mounted)</label>
              <div style={{ display: 'flex', gap: 8 }}>
                <input
                  id="cfg-photos-local"
                  className="input mono"
                  style={{ flex: 1 }}
                  placeholder="/Volumes/photo/Published"
                  value={form.synologyPhotosLocalPath}
                  onChange={(e) => setForm({ ...form, synologyPhotosLocalPath: e.target.value })}
                />
                {isDesktopApp() && (
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={async () => {
                      const chosen = await pickNativeDirectory(form.synologyPhotosLocalPath);
                      if (chosen) setForm({ ...form, synologyPhotosLocalPath: chosen });
                    }}
                  >
                    <FolderOpen size={14} />
                    Browse…
                  </button>
                )}
              </div>
            </div>
          </>
        )}

        <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
          <button id="btn-test-nas" className="btn" onClick={handleTestNas} disabled={testing}>
            <Plug size={14} />
            {testing ? 'Testing Connection...' : 'Test NAS Connection'}
          </button>

          {testResult && (
            <span
              style={{
                display: 'inline-flex',
                alignItems: 'center',
                gap: 6,
                fontSize: 12.5,
                color: testResult.reachable ? 'var(--status-synced)' : 'var(--status-danger)',
              }}
            >
              {testResult.reachable ? <CheckCircle2 size={15} /> : <XCircle size={15} />}
              {testResult.message}
              {testResult.latencyMs !== undefined ? ` (${testResult.latencyMs}ms)` : ''}
            </span>
          )}
        </div>
      </section>

      <section className="panel-card">
        <h2>Synology Photos Publish Export</h2>
        <div className="field-row">
          <div className="field">
            <label htmlFor="cfg-publish-max-edge">Max Long Edge (px)</label>
            <input
              id="cfg-publish-max-edge"
              type="number"
              min={0}
              max={12000}
              className="input mono"
              value={form.publishMaxEdgePx}
              onChange={(e) =>
                setForm({ ...form, publishMaxEdgePx: Math.max(0, Number(e.target.value) || 0) })
              }
            />
            <span className="field-hint">
              Recommended: <span className="mono">2560</span>. Set <span className="mono">0</span> for full resolution.
            </span>
          </div>
          <div className="field">
            <label htmlFor="cfg-publish-quality">JPEG Quality (60–100)</label>
            <input
              id="cfg-publish-quality"
              type="number"
              min={60}
              max={100}
              className="input mono"
              value={form.publishJpegQuality}
              onChange={(e) =>
                setForm({
                  ...form,
                  publishJpegQuality: Math.min(100, Math.max(60, Number(e.target.value) || 85)),
                })
              }
            />
          </div>
        </div>
      </section>

      <section className="panel-card">
        <h2>Custom Ingest Folders</h2>
        <div className="field">
          <label htmlFor="cfg-extra-devices">Additional Device Paths (one per line)</label>
          <textarea
            id="cfg-extra-devices"
            className="input mono"
            rows={3}
            placeholder="/Users/you/Desktop/CameraDump"
            value={extraPathsText}
            onChange={(e) => setExtraPathsText(e.target.value)}
            style={{ resize: 'vertical' }}
          />
          <span className="field-hint">
            SD cards mounted in <span className="mono">/Volumes</span> on macOS are detected
            automatically.
          </span>
        </div>

        <div style={{ display: 'flex', gap: 10 }}>
          <button id="btn-save-settings" className="btn btn-primary" onClick={handleSave} disabled={saving}>
            <Save size={14} />
            {saving ? 'Saving...' : 'Save Settings'}
          </button>
        </div>
      </section>

      <section className="panel-card">
        <h2>Safe Local Sandbox</h2>
        <div style={{ fontSize: 13, color: 'var(--text-secondary)', lineHeight: 1.55 }}>
          Seeds an isolated mock Mac archive, mock Synology NAS, and mock Leica SD card inside{' '}
          <span className="mono">{sandbox?.sandboxRoot ?? '~/.eridani/sandbox'}</span> so you can
          safely test ingest, RAW+JPEG grouping, RapidRAW <span className="mono">.rrdata</span>{' '}
          diffs, and checksum-verified offloading before connecting your real Synology NAS.
        </div>
        <div>
          <button
            id="btn-reseed-sandbox"
            className="btn"
            onClick={onLaunchSandbox}
            disabled={launchingSandbox}
          >
            <Sparkles size={14} />
            {launchingSandbox
              ? 'Initializing Sandbox...'
              : sandbox?.active
                ? 'Reset Local Sandbox'
                : 'Launch Safe Local Sandbox'}
          </button>
        </div>
      </section>
    </div>
  );
}
