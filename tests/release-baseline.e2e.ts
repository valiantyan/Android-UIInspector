import { execFileSync } from 'node:child_process';
import { existsSync, statSync } from 'node:fs';
import { describe, test as base } from '@e2e-dev/desktop';
import { expect } from 'e2e';
import {
  cleanupIsolatedE2eConfig,
  resetIsolatedE2eConfig,
  snapshotHostConfig,
} from './isolated-config.ts';

interface BaselineTarget {
  readonly serial: string;
  readonly model: string;
  readonly apiLevel: string;
  readonly pkg: string;
  readonly pid: number;
  readonly screenWidth: number;
  readonly screenHeight: number;
}

interface HostMemorySample {
  readonly pid: number;
  readonly footprintMb: number;
  readonly rssMb: number;
}

function runAdb(args: readonly string[]): string {
  return execFileSync('adb', args, { encoding: 'utf8', timeout: 15_000 }).trim();
}

function readPid(serial: string, pkg: string): number | null {
  try {
    const out = runAdb(['-s', serial, 'shell', 'pidof', pkg]);
    const pid = Number.parseInt(out.split(/\s+/)[0] ?? '', 10);
    return Number.isFinite(pid) && pid > 0 ? pid : null;
  } catch {
    return null;
  }
}

function readTargetPssKb(serial: string, pkg: string): number {
  const out = runAdb(['-s', serial, 'shell', 'dumpsys', 'meminfo', pkg]);
  const match = out.match(/TOTAL\s+(\d+)/);
  if (!match) {
    throw new Error('Unable to parse TOTAL PSS from dumpsys meminfo');
  }
  return Number.parseInt(match[1]!, 10);
}

function parseDisplaySize(serial: string): { width: number; height: number } {
  const out = runAdb(['-s', serial, 'shell', 'wm', 'size']);
  const match =
    out.match(/Override size:\s*(\d+)x(\d+)/) ?? out.match(/Physical size:\s*(\d+)x(\d+)/);
  if (!match) {
    throw new Error(`Unable to parse display size from wm size: ${out}`);
  }
  return {
    width: Number.parseInt(match[1]!, 10),
    height: Number.parseInt(match[2]!, 10),
  };
}

function resolveBaselineTarget(): BaselineTarget {
  const devicesOut = runAdb(['devices', '-l']);
  const onlineLine = devicesOut
    .split('\n')
    .slice(1)
    .map((line) => line.trim())
    .find((line) => line.length > 0 && /\sdevice(\s|$)/.test(line));
  if (!onlineLine) {
    throw new Error('No online ADB device connected');
  }
  const serial = onlineLine.split(/\s+/)[0]!;
  const model = runAdb(['-s', serial, 'shell', 'getprop', 'ro.product.model']).replace(/_/g, ' ');
  const apiLevel = runAdb(['-s', serial, 'shell', 'getprop', 'ro.build.version.sdk']);
  const pkg = process.env.AUI_E2E_PKG?.trim() || 'com.example.inspectordemo';
  const { width, height } = parseDisplaySize(serial);

  let pid = readPid(serial, pkg);
  if (pid === null) {
    runAdb([
      '-s',
      serial,
      'shell',
      'monkey',
      '-p',
      pkg,
      '-c',
      'android.intent.category.LAUNCHER',
      '1',
    ]);
    pid = readPid(serial, pkg);
  }
  if (pid === null) {
    throw new Error(`Target debuggable app is not running on ${serial}`);
  }

  return { serial, model, apiLevel, pkg, pid, screenWidth: width, screenHeight: height };
}

function sampleHostMemory(): HostMemorySample {
  const pidRaw = execFileSync(
    'pgrep',
    ['-n', '-f', 'target/e2e/AndroidUIInspector.app/Contents/MacOS/inspector-app'],
    { encoding: 'utf8', timeout: 5_000 },
  ).trim();
  const pid = Number.parseInt(pidRaw, 10);
  if (!Number.isFinite(pid) || pid <= 0) {
    throw new Error(`Unable to locate running inspector-app PID: ${pidRaw}`);
  }

  const rssKbRaw = execFileSync('ps', ['-o', 'rss=', '-p', String(pid)], {
    encoding: 'utf8',
    timeout: 5_000,
  }).trim();
  const rssKb = Number.parseInt(rssKbRaw, 10);
  if (!Number.isFinite(rssKb) || rssKb <= 0) {
    throw new Error(`Unable to read RSS for PID ${pid}: ${rssKbRaw}`);
  }

  const fpOut = execFileSync('footprint', ['-p', String(pid)], {
    encoding: 'utf8',
    timeout: 10_000,
  });
  const fpMatch = fpOut.match(/Footprint:\s*([\d.]+)\s*(B|KB|MB|GB)/i);
  if (!fpMatch) {
    throw new Error(`Unable to parse footprint output for PID ${pid}`);
  }
  const value = Number.parseFloat(fpMatch[1]!);
  const unit = fpMatch[2]!.toUpperCase();
  const footprintMb =
    unit === 'GB'
      ? value * 1024
      : unit === 'MB'
        ? value
        : unit === 'KB'
          ? value / 1024
          : value / (1024 * 1024);

  return {
    pid,
    footprintMb: Number(footprintMb.toFixed(1)),
    rssMb: Number((rssKb / 1024).toFixed(1)),
  };
}

function escapeRegExp(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function percentile(sorted: readonly number[], p: number): number {
  const idx = Math.min(sorted.length - 1, Math.floor((sorted.length * p) / 100));
  return sorted[idx]!;
}

const test = base.extend<{ target: BaselineTarget }>({
  target: async ({}, use) => {
    const hostBefore = snapshotHostConfig();
    resetIsolatedE2eConfig();
    try {
      const target = resolveBaselineTarget();
      expect(target.pid).toBeGreaterThan(0);
      await use(target);
    } finally {
      cleanupIsolatedE2eConfig();
      const hostAfter = snapshotHostConfig();
      expect(hostAfter).toEqual(hostBefore);
    }
  },
});

describe('Release real-device baseline benchmark', { platforms: ['macos'] }, () => {
  test('records cold/warm launch, workspace switch, 20x snapshot refreshes, and host footprint RSS without touching host config', async ({
    app,
    desktop,
    screen,
    target,
  }) => {
    const targetPssBeforeKb = readTargetPssKb(target.serial, target.pkg);

    // 1. Cold open + Launcher ready
    const tCold0 = Date.now();
    await app.open();
    const win1 = await desktop.window({ title: 'Android UI Inspector' });
    expect(await win1.title()).toBe('Android UI Inspector');
    await expect(screen.getByTestId('launcher-dev-0')).toContainText(target.serial, {
      timeout: 15_000,
    });
    const procRegex = new RegExp(escapeRegExp(target.pkg));
    const procBtn1 = screen.getByRole('button', procRegex).first();
    await expect(procBtn1).toBeVisible({ timeout: 15_000 });
    const coldOpenMs = Date.now() - tCold0;
    const launcherMem = sampleHostMemory();

    // 2. Warm open + Launcher ready
    const tWarm0 = Date.now();
    await app.open();
    const win2 = await desktop.window({ title: 'Android UI Inspector' });
    expect(await win2.title()).toBe('Android UI Inspector');
    await expect(screen.getByTestId('launcher-dev-0')).toContainText(target.serial, {
      timeout: 15_000,
    });
    const procBtn2 = screen.getByRole('button', procRegex).first();
    await expect(procBtn2).toBeVisible({ timeout: 15_000 });
    const warmOpenMs = Date.now() - tWarm0;
    await procBtn2.tap();

    // 3. Workspace switch (attach or reuse probe + first snapshot rendered)
    const startBtn = screen.getByTestId('launcher-start-btn');
    await expect(startBtn).toContainText('开始调试', { timeout: 15_000 });
    const tWs0 = Date.now();
    await startBtn.tap();
    await expect(screen.getByTestId('workspace-mode-badge')).toContainText('探针已挂载', {
      timeout: 20_000,
    });
    await expect(screen.getByTestId('phone-screen-stage')).toBeVisible({ timeout: 10_000 });
    const workspaceSwitchMs = Date.now() - tWs0;
    const workspaceMemBefore = sampleHostMemory();

    // 4. Pause auto-sync and measure 20 consecutive manual snapshot refreshes
    const autoSyncBtn = screen.getByTestId('btn-auto-sync');
    const wasAutoSyncOn = ((await autoSyncBtn.textContent()) ?? '').includes('开');
    if (wasAutoSyncOn) {
      await autoSyncBtn.tap();
      await expect(autoSyncBtn).toContainText('自动同步: 关');
    }

    const refreshBtn = screen.getByTestId('btn-refresh-snap');
    const statusBar = screen.getByTestId('status-bar-text');
    const refreshTimesMs: number[] = [];
    for (let i = 0; i < 20; i++) {
      await expect(refreshBtn).toContainText('刷新 (⌘R)', { timeout: 10_000 });
      const t0 = Date.now();
      await refreshBtn.tap();
      await expect(refreshBtn).not.toContainText('刷新中', { timeout: 10_000 });
      await expect(statusBar).toContainText('个窗口快照', { timeout: 10_000 });
      refreshTimesMs.push(Date.now() - t0);
    }

    const workspaceMemAfter = sampleHostMemory();
    const targetPssAfterKb = readTargetPssKb(target.serial, target.pkg);
    const sorted = [...refreshTimesMs].sort((a, b) => a - b);
    const minMs = sorted[0]!;
    const p50Ms = percentile(sorted, 50);
    const p95Ms = percentile(sorted, 95);
    const maxMs = sorted[sorted.length - 1]!;

    // Privacy-safe structured baseline log (never prints package name)
    const appBin = 'target/e2e/AndroidUIInspector.app/Contents/MacOS/inspector-app';
    const relBin = 'target/release/inspector-app';
    const appSize = existsSync(appBin) ? statSync(appBin).size : 0;
    const isRelease = existsSync(relBin) && statSync(relBin).size === appSize;
    console.log(
      `[Release Baseline] profile=${isRelease ? 'release' : 'debug'} binary_bytes=${appSize} device=${target.model} api=${target.apiLevel} screen=${target.screenWidth}x${target.screenHeight}`,
    );
    console.log(
      `[Release Baseline] cold_open_ms=${coldOpenMs} warm_open_ms=${warmOpenMs} workspace_switch_ms=${workspaceSwitchMs}`,
    );
    console.log(
      `[Release Baseline] refresh_20x_ms: min=${minMs} p50=${p50Ms} p95=${p95Ms} max=${maxMs} samples=[${refreshTimesMs.join(',')}]`,
    );
    console.log(
      `[Release Baseline] host_launcher: footprint=${launcherMem.footprintMb}MB rss=${launcherMem.rssMb}MB`,
    );
    console.log(
      `[Release Baseline] host_workspace_before: footprint=${workspaceMemBefore.footprintMb}MB rss=${workspaceMemBefore.rssMb}MB`,
    );
    console.log(
      `[Release Baseline] host_workspace_after_20x: footprint=${workspaceMemAfter.footprintMb}MB rss=${workspaceMemAfter.rssMb}MB`,
    );
    console.log(
      `[Release Baseline] target_pss_kb: before=${targetPssBeforeKb} after=${targetPssAfterKb} delta=${targetPssAfterKb - targetPssBeforeKb}`,
    );

    expect(coldOpenMs).toBeGreaterThan(0);
    expect(warmOpenMs).toBeGreaterThan(0);
    expect(workspaceSwitchMs).toBeGreaterThan(0);
    expect(refreshTimesMs.length).toBe(20);
    expect(launcherMem.footprintMb).toBeGreaterThan(0);
    expect(launcherMem.rssMb).toBeGreaterThan(0);
    expect(workspaceMemAfter.footprintMb).toBeGreaterThan(0);
    expect(workspaceMemAfter.rssMb).toBeGreaterThan(0);
    expect(readPid(target.serial, target.pkg)).toBe(target.pid);
  });
});
