import { describe, test as base } from '@e2e-dev/desktop';
import { expect } from 'e2e';
import {
  DEFAULT_SAMPLE_PKG,
  type DeviceGroundTruth,
  connectWorkspace,
  deviceButtonBySerial,
  ensureAppRunning,
  openReadyLauncher,
  readClipboard,
  readPid,
  resolveDeviceGroundTruth,
  runAdb,
  triggerAppNetworkTraffic,
} from './e2e-helpers.ts';
import {
  cleanupIsolatedE2eConfig,
  cleanupIsolatedE2eExportDir,
  resetIsolatedE2eConfig,
  resetIsolatedE2eExportDir,
  snapshotHostConfig,
} from './isolated-config.ts';

const test = base.extend<{ truth: DeviceGroundTruth }>({
  truth: async ({}, use) => {
    const hostBefore = snapshotHostConfig();
    resetIsolatedE2eConfig();
    resetIsolatedE2eExportDir();
    let truth: DeviceGroundTruth | null = null;
    try {
      truth = resolveDeviceGroundTruth();
      expect(truth.serial.length).toBeGreaterThan(0);
      expect(truth.pid).toBeGreaterThan(0);
      await use(truth);
    } finally {
      if (truth) {
        ensureAppRunning(truth.serial, truth.pkg);
      }
      cleanupIsolatedE2eConfig();
      cleanupIsolatedE2eExportDir();
      const hostAfter = snapshotHostConfig();
      expect(hostAfter).toEqual(hostBefore);
    }
  },
});

describe('WP-02 desktop bug, concurrency, and resilience regressions', { platforms: ['macos'] }, () => {
  test('closing ADB window during device refresh never deadlocks main window scanning state', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await openReadyLauncher(app, desktop, screen, truth);
    const mainWin = await desktop.window({ title: 'Android UI Inspector' });

    // Act: repeat triggering device rescan from ADB child window and immediately closing it
    for (let round = 0; round < 2; round++) {
      const adbWin = await desktop.waitForWindow(
        () => screen.getByTestId('launcher-open-adb-window').tap(),
        { timeout: 15_000 },
      );
      expect(await adbWin.title()).toContain('ADB 命令中心');
      await expect(screen.getByTestId('btn-adb-rescan-devices')).toBeVisible({ timeout: 10_000 });
      await screen.getByTestId('btn-adb-rescan-devices').tap();
      await adbWin.close();
      await expect.poll(() => adbWin.isClosed(), { timeout: 10_000 }).toBe(true);

      // Assert: main window finishes scan cleanly and is NOT stuck in ScanningDevices
      await mainWin.activate();
      await expect(screen.getByTestId('launcher-rescan')).toContainText('重新扫描', {
        timeout: 15_000,
      });
      await expect(screen.getByTestId('launcher-start-btn')).toContainText('开始调试', {
        timeout: 15_000,
      });
      await expect(deviceButtonBySerial(screen, truth.serial)).toBeVisible({
        timeout: 10_000,
      });
    }
  });

  test('diff drawer single-property restore removes entry cleanly via native ResetProperty without reverse diff', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await connectWorkspace(app, desktop, screen, truth);
    const autoSyncBtn = screen.getByTestId('btn-auto-sync');
    if (((await autoSyncBtn.textContent()) ?? '').includes('开')) {
      await autoSyncBtn.tap();
      await expect(autoSyncBtn).toContainText('自动同步: 关', { timeout: 10_000 });
    }

    const incWidth = screen.getByTestId('inc-width');
    if (truth.pkg === DEFAULT_SAMPLE_PKG) {
      const searchBox = screen.getByRole('textbox', '搜索 ID / 类名 / 文案 (⌘F)');
      await searchBox.fill('tv_app_title');
      await expect(screen.getByTestId('tree-match-count')).toContainText('1 项', { timeout: 10_000 });
      await screen.getByRole('treeitem', /tv_app_title/).first().tap();
      await screen.getByTestId('btn-clear-tree-search').tap();
    } else if (!(await incWidth.isVisible())) {
      const searchBox = screen.getByRole('textbox', '搜索 ID / 类名 / 文案 (⌘F)');
      await searchBox.fill('ComposeView');
      await expect(screen.getByTestId('tree-match-count')).toContainText('项', { timeout: 10_000 });
      await desktop.keyboard.press('Enter');
      await desktop.keyboard.press('Escape');
    }
    await expect(incWidth).toBeVisible({ timeout: 10_000 });
    const dirtyIndicator = screen.getByTestId('status-dirty-indicator');
    await expect(dirtyIndicator).not.toContainText('存在内存热修改');

    // Act 1: Hot-edit width and open Diff drawer
    await incWidth.tap();
    await expect(dirtyIndicator).toContainText('存在内存热修改', { timeout: 10_000 });
    const toggleDiffBtn = screen.getByTestId('btn-toggle-diff');
    await expect(toggleDiffBtn).toContainText('Diff (1)', { timeout: 10_000 });
    await toggleDiffBtn.tap();
    await expect(screen.getByTestId('diff-drawer-header')).toContainText('热改 Diff 清单 (1)', {
      timeout: 10_000,
    });
    const resetRowBtn = screen.getByTestId('diff-reset-0');
    await expect(resetRowBtn).toBeVisible({ timeout: 10_000 });

    // Act 2: Single-property restore inside Diff drawer
    await resetRowBtn.tap();

    // Assert: entry disappears permanently (no reverse diff inserted) and dirty state clears
    await expect(resetRowBtn).toBeHidden({ timeout: 10_000 });
    await expect(toggleDiffBtn).toBeHidden({ timeout: 10_000 });
    await expect(screen.getByTestId('diff-drawer-header')).toContainText('热改 Diff 清单 (0)', {
      timeout: 10_000,
    });
    await expect(screen.getByTestId('diff-empty')).toBeVisible({ timeout: 10_000 });
    await expect(dirtyIndicator).not.toContainText('存在内存热修改', { timeout: 10_000 });
    await expect(screen.getByTestId('status-bar-text')).toContainText('已还原 width 热修改属性', {
      timeout: 10_000,
    });
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
  });

  test('network window retains captured requests and export actions after target app is force-stopped', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await connectWorkspace(app, desktop, screen, truth);
    const netWin = await desktop.waitForWindow(
      () => screen.getByTestId('btn-open-network-window').tap(),
      { timeout: 15_000 },
    );
    expect(await netWin.title()).toContain('网络请求');
    await expect(screen.getByTestId('net-capture-status')).toContainText('采集中', {
      timeout: 10_000,
    });

    const counter = screen.getByTestId('net-status-counter');
    let interactions = 0;
    let capturedBeforeCrash = 0;
    await expect
      .poll(
        async () => {
          const text = (await counter.textContent()) ?? '';
          const m = text.match(/(\d+)\s*\/\s*(\d+)\s*条/);
          capturedBeforeCrash = m ? Number.parseInt(m[2]!, 10) : 0;
          if (capturedBeforeCrash < 1 && interactions < 3) {
            interactions += 1;
            triggerAppNetworkTraffic(truth.serial, truth.pkg, truth.screenWidth, truth.screenHeight);
          }
          return capturedBeforeCrash;
        },
        { timeout: 25_000, intervals: [500, 1000, 1500] },
      )
      .toBeGreaterThanOrEqual(1);

    const firstUrlCard = screen
      .getByRole('button', /^(GET|POST|PUT|DELETE|PATCH|HEAD)\s+https?:\/\//i)
      .first();
    await expect(firstUrlCard).toBeVisible({ timeout: 10_000 });

    // Act: force-stop target app while Network window is open
    runAdb(['-s', truth.serial, 'shell', 'am', 'force-stop', truth.pkg]);
    await expect.poll(() => readPid(truth.serial, truth.pkg), { timeout: 10_000 }).toBeNull();

    // Assert 1: status flips to disconnected, yet list is NOT blank and retains all records
    await expect(screen.getByTestId('net-capture-status')).toContainText('未连接', {
      timeout: 15_000,
    });
    await expect(counter).toContainText(
      new RegExp(`${capturedBeforeCrash}\\s*/\\s*${capturedBeforeCrash}\\s*条`),
      { timeout: 10_000 },
    );
    await expect(firstUrlCard).toBeVisible({ timeout: 10_000 });

    // Assert 2: copying cURL after disconnect still succeeds and strips Content-Length
    const firstCopyBtn = screen.getByRole('button', '复制 cURL').first();
    await expect(firstCopyBtn).toBeVisible({ timeout: 10_000 });
    await firstCopyBtn.tap();
    await expect(screen.getByTestId('net-status-toast')).toContainText('已复制 cURL', {
      timeout: 10_000,
    });
    const copiedCurl = readClipboard();
    expect(copiedCurl).toContain('curl --request ');
    expect(copiedCurl.toLowerCase()).not.toContain('content-length:');

    // Assert 3: export dropdown remains enabled and lists all captured records for export
    const exportBtn = screen.getByTestId('btn-net-export');
    await expect(exportBtn).toBeVisible({ timeout: 10_000 });
    await exportBtn.tap();
    await expect(screen.getByTestId('net-export-menu')).toBeVisible({ timeout: 10_000 });
    await expect(screen.getByTestId('btn-net-export-all')).toContainText(
      `${capturedBeforeCrash} 条`,
      { timeout: 10_000 },
    );
    await exportBtn.tap();
    await expect(screen.getByTestId('net-export-menu')).toBeHidden({ timeout: 10_000 });
  });
});
