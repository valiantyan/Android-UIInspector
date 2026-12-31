import { describe, test as base } from '@e2e-dev/desktop';
import { expect } from 'e2e';
import {
  DEFAULT_SAMPLE_PKG,
  DEFAULT_SAMPLE_RELEASE_PKG,
  deviceButtonBySerial,
  ensureAppRunning,
  processButtonByPkg,
  readClipboard,
  readPid,
  resolveOnlineSerial,
  runAdb,
} from './e2e-helpers.ts';
import {
  cleanupIsolatedE2eConfig,
  cleanupIsolatedE2eExportDir,
  resetIsolatedE2eConfig,
  resetIsolatedE2eExportDir,
  snapshotHostConfig,
} from './isolated-config.ts';

interface CoverageTruth {
  readonly serial: string;
  readonly releasePkg: string;
}

const test = base.extend<{ truth: CoverageTruth }>({
  truth: async ({}, use) => {
    const hostBefore = snapshotHostConfig();
    resetIsolatedE2eConfig();
    resetIsolatedE2eExportDir();
    const serial = resolveOnlineSerial();
    try {
      await use({ serial, releasePkg: DEFAULT_SAMPLE_RELEASE_PKG });
    } finally {
      // Stop release demo and restore default debug sample-app foreground for downstream suites
      try {
        runAdb(['-s', serial, 'shell', 'am', 'force-stop', DEFAULT_SAMPLE_RELEASE_PKG]);
        ensureAppRunning(serial, DEFAULT_SAMPLE_PKG);
      } catch {
        // Best-effort restore
      }
      cleanupIsolatedE2eConfig();
      cleanupIsolatedE2eExportDir();
      const hostAfter = snapshotHostConfig();
      expect(hostAfter).toEqual(hostBefore);
    }
  },
});

describe('Coverage gaps: SetupGuide health check and Release read-only fallback', { platforms: ['macos'] }, () => {
  test('opens SetupGuide health check page, verifies ADB health, copies brew command, rechecks, and returns to Launcher', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await app.open();
    const mainWin = await desktop.window({ title: 'Android UI Inspector' });
    expect(await mainWin.title()).toBe('Android UI Inspector');
    await expect(deviceButtonBySerial(screen, truth.serial)).toBeVisible({ timeout: 15_000 });

    // Act 1: Navigate to SetupGuide via Launcher titlebar button
    await screen.getByTestId('launcher-open-health').tap();

    // Assert 1: Health badge reports ADB healthy and configuration controls are visible
    const badge = screen.getByTestId('setup-health-badge');
    await expect(badge).toContainText('ADB 正常', { timeout: 15_000 });
    await expect(screen.getByTestId('setup-copy-brew')).toBeVisible();
    await expect(screen.getByTestId('setup-pick-adb')).toBeVisible();
    await expect(screen.getByTestId('setup-enter-launcher')).toBeVisible();

    // Act 2: Copy Homebrew install command -> clipboard matches exact command
    await screen.getByTestId('setup-copy-brew').tap();
    await expect
      .poll(() => readClipboard(), { timeout: 5_000 })
      .toContain('brew install android-platform-tools');

    // Act 3: Trigger manual recheck -> returns to healthy state
    await screen.getByTestId('setup-recheck-btn').tap();
    await expect(badge).toContainText('ADB 正常', { timeout: 15_000 });

    // Act 4: Return to Launcher cleanly
    await screen.getByTestId('setup-enter-launcher').tap();
    await expect(screen.getByTestId('launcher-start-btn')).toBeVisible({ timeout: 15_000 });
    await expect(deviceButtonBySerial(screen, truth.serial)).toBeVisible({ timeout: 15_000 });
  });

  test('degrades gracefully to Read-Only Fallback when attaching to non-debuggable Release sample app', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange: Ensure non-debuggable Release variant of sample-app is installed & running in foreground
    const releasePid = ensureAppRunning(truth.serial, truth.releasePkg);
    expect(releasePid).toBeGreaterThan(0);

    await app.open();
    const mainWin = await desktop.window({ title: 'Android UI Inspector' });
    expect(await mainWin.title()).toBe('Android UI Inspector');

    const devBtn = deviceButtonBySerial(screen, truth.serial);
    await expect(devBtn).toBeVisible({ timeout: 15_000 });
    await devBtn.tap();

    const releaseProcBtn = processButtonByPkg(screen, truth.releasePkg);
    const toggleReleaseBtn = screen.getByTestId('launcher-toggle-release');
    await expect(toggleReleaseBtn).toContainText('显示 Release (只读)', { timeout: 10_000 });
    await expect(releaseProcBtn).toBeHidden();

    // Act 1: Enable Release process listing and select non-debuggable sample app
    await toggleReleaseBtn.tap();
    await expect(toggleReleaseBtn).toContainText('已含 Release (只读)', { timeout: 10_000 });
    await expect(releaseProcBtn).toBeVisible({ timeout: 15_000 });
    await expect(releaseProcBtn).toContainText(`PID ${releasePid}`);
    await releaseProcBtn.tap();

    // Act 2: Start debugging -> connects in Read-Only Fallback mode via uiautomator
    await screen.getByTestId('launcher-start-btn').tap();

    // Assert 1: Workspace enters Read-Only Fallback mode with valid screen + hierarchy tree and NO hot-edit buttons
    await expect(screen.getByTestId('workspace-mode-badge')).toContainText('只读降级模式', {
      timeout: 25_000,
    });
    await expect(screen.getByTestId('workspace-target-label')).toContainText(truth.releasePkg);
    await expect(screen.getByTestId('phone-screen-stage')).toBeVisible({ timeout: 15_000 });
    await expect(screen.getByTestId('copy-node-class')).toBeVisible({ timeout: 10_000 });
    await expect(screen.getByTestId('inc-width')).toBeHidden();

    // Assert 2: Network Window reports Read-Only Fallback limitation cleanly without crashing
    const netWin = await desktop.waitForWindow(
      () => screen.getByTestId('btn-open-network-window').tap(),
      { timeout: 15_000 },
    );
    expect(await netWin.title()).toContain('网络请求');
    await expect(screen.getByTestId('net-capture-status')).toContainText('只读降级', {
      timeout: 10_000,
    });
    await netWin.close();
    expect(readPid(truth.serial, truth.releasePkg)).toBe(releasePid);
  });
});
