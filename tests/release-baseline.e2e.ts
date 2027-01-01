import { existsSync, statSync } from 'node:fs';
import { describe, test as base } from '@e2e-dev/desktop';
import { expect } from 'e2e';
import {
  type DeviceGroundTruth,
  deviceButtonBySerial,
  processButtonByPkg,
  readPid,
  readTargetPssKb,
  resolveDeviceGroundTruth,
  sampleHostMemory,
} from './e2e-helpers.ts';
import {
  cleanupIsolatedE2eConfig,
  cleanupIsolatedE2eExportDir,
  resetIsolatedE2eConfig,
  resetIsolatedE2eExportDir,
  snapshotHostConfig,
} from './isolated-config.ts';

function percentile(sorted: readonly number[], p: number): number {
  const idx = Math.min(sorted.length - 1, Math.floor((sorted.length * p) / 100));
  return sorted[idx]!;
}

const test = base.extend<{ target: DeviceGroundTruth }>({
  target: async ({}, use) => {
    const hostBefore = snapshotHostConfig();
    resetIsolatedE2eConfig();
    resetIsolatedE2eExportDir();
    try {
      const target = resolveDeviceGroundTruth();
      expect(target.pid).toBeGreaterThan(0);
      await use(target);
    } finally {
      cleanupIsolatedE2eConfig();
      cleanupIsolatedE2eExportDir();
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
    const devBtn1 = deviceButtonBySerial(screen, target.serial);
    await expect(devBtn1).toBeVisible({ timeout: 15_000 });
    await devBtn1.tap();
    const procBtn1 = processButtonByPkg(screen, target.pkg);
    await expect(procBtn1).toBeVisible({ timeout: 15_000 });
    const coldOpenMs = Date.now() - tCold0;
    const launcherMem = sampleHostMemory();

    // 2. Warm open + Launcher ready
    const tWarm0 = Date.now();
    await app.open();
    const win2 = await desktop.window({ title: 'Android UI Inspector' });
    expect(await win2.title()).toBe('Android UI Inspector');
    const devBtn2 = deviceButtonBySerial(screen, target.serial);
    await expect(devBtn2).toBeVisible({ timeout: 15_000 });
    await devBtn2.tap();
    const procBtn2 = processButtonByPkg(screen, target.pkg);
    await expect(procBtn2).toBeVisible({ timeout: 15_000 });
    const warmOpenMs = Date.now() - tWarm0;
    await procBtn2.tap();

    // 3. Workspace switch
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

    // Privacy-safe structured baseline log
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
