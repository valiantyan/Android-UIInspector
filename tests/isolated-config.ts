import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, rmSync, statSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import path from 'node:path';

export interface HostConfigSnapshot {
  readonly path: string;
  readonly exists: boolean;
  readonly mtimeMs: number | null;
  readonly sha256: string | null;
}

export function resolveIsolatedE2eConfigPath(): string {
  const fromEnv = process.env.AUI_CONFIG_PATH?.trim();
  if (fromEnv) {
    return fromEnv;
  }
  return path.join(tmpdir(), 'android-ui-inspector-e2e', 'config.json');
}

export function resolveIsolatedE2eExportDir(): string {
  const fromEnv = process.env.AUI_EXPORT_DIR?.trim();
  if (fromEnv) {
    return fromEnv;
  }
  return path.join(tmpdir(), 'android-ui-inspector-e2e', 'exports');
}

export function hostDefaultConfigPath(): string {
  return path.join(
    homedir(),
    'Library',
    'Application Support',
    'Android-UIInspector',
    'config.json',
  );
}

export function snapshotHostConfig(): HostConfigSnapshot {
  const filePath = hostDefaultConfigPath();
  if (!existsSync(filePath)) {
    return { path: filePath, exists: false, mtimeMs: null, sha256: null };
  }
  const st = statSync(filePath);
  const sha256 = createHash('sha256').update(readFileSync(filePath)).digest('hex');
  return { path: filePath, exists: true, mtimeMs: st.mtimeMs, sha256 };
}

export function resetIsolatedE2eConfig(): string {
  const configPath = resolveIsolatedE2eConfigPath();
  rmSync(configPath, { force: true });
  mkdirSync(path.dirname(configPath), { recursive: true });
  return configPath;
}

export function cleanupIsolatedE2eConfig(): void {
  const configPath = resolveIsolatedE2eConfigPath();
  rmSync(configPath, { force: true });
}

export function resetIsolatedE2eExportDir(): string {
  const exportDir = resolveIsolatedE2eExportDir();
  rmSync(exportDir, { recursive: true, force: true });
  mkdirSync(exportDir, { recursive: true });
  return exportDir;
}

export function cleanupIsolatedE2eExportDir(): void {
  const exportDir = resolveIsolatedE2eExportDir();
  rmSync(exportDir, { recursive: true, force: true });
}
