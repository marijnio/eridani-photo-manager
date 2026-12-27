import { setApiBaseUrl } from './client';

interface TauriInternals {
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
}

function getTauriInternals(): TauriInternals | null {
  if (typeof window === 'undefined') return null;
  const win = window as unknown as { __TAURI_INTERNALS__?: TauriInternals };
  return win.__TAURI_INTERNALS__?.invoke ? win.__TAURI_INTERNALS__ : null;
}

export function isDesktopApp(): boolean {
  return getTauriInternals() !== null;
}

export async function initDesktopBridge(): Promise<void> {
  const tauri = getTauriInternals();
  if (!tauri) return;
  try {
    const serverUrl = await tauri.invoke<string>('get_server_url');
    if (serverUrl) {
      setApiBaseUrl(serverUrl);
    }
  } catch (err) {
    console.warn('Could not fetch Tauri embedded server URL:', err);
  }
}

export async function pickNativeDirectory(defaultPath?: string): Promise<string | null> {
  const tauri = getTauriInternals();
  if (!tauri) return null;
  return tauri.invoke<string | null>('pick_directory', {
    defaultPath: defaultPath || undefined,
  });
}

export async function pickNativeFile(defaultPath?: string): Promise<string | null> {
  const tauri = getTauriInternals();
  if (!tauri) return null;
  return tauri.invoke<string | null>('pick_file', {
    defaultPath: defaultPath || undefined,
  });
}
