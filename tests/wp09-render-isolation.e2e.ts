import { describe, test as base } from '@e2e-dev/desktop';
import { expect } from 'e2e';
import {
  DEFAULT_SAMPLE_PKG,
  type DeviceGroundTruth,
  connectWorkspace,
  ensureAppRunning,
  parsePixelWidthFromBounds,
  readPid,
  resolveDeviceGroundTruth,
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
        ensureAppRunning(truth.serial, DEFAULT_SAMPLE_PKG);
      }
      cleanupIsolatedE2eConfig();
      cleanupIsolatedE2eExportDir();
      const hostAfter = snapshotHostConfig();
      expect(hostAfter).toEqual(hostBefore);
    }
  },
});

describe(
  'WP-09 render isolation, Click-to-Edit properties, standalone window reuse (<5ms), and unclipped popovers',
  { platforms: ['macos'] },
  () => {
    test('Click-to-Edit keeps idle properties as static pills, activates single input on click, cancels on Esc, commits live pixel delta on Enter, and resets cleanly', async ({
      app,
      desktop,
      screen,
      truth,
    }) => {
      // Arrange: connect workspace, pause auto-sync, and select `tv_app_title`
      await connectWorkspace(app, desktop, screen, truth);
      const autoSyncBtn = screen.getByTestId('btn-auto-sync');
      if (((await autoSyncBtn.textContent()) ?? '').includes('开')) {
        await autoSyncBtn.tap();
        await expect(autoSyncBtn).toContainText('自动同步: 关', { timeout: 10_000 });
      }

      const searchBox = screen.getByRole('textbox', '搜索 ID / 类名 / 文案 (⌘F)');
      await searchBox.fill('tv_app_title');
      await expect(screen.getByTestId('tree-match-count')).toContainText('1 项', {
        timeout: 10_000,
      });
      await desktop.keyboard.press('Enter');
      await desktop.keyboard.press('Escape');
      await expect(screen.getByTestId('tree-match-count')).toBeHidden({ timeout: 10_000 });

      const widthPill = screen.getByTestId('prop-val-width');
      const heightPill = screen.getByTestId('prop-val-height');
      const padLeftPill = screen.getByTestId('prop-val-padding_left');
      const boundsBtn = screen.getByTestId('copy-node-bounds');
      const dirtyIndicator = screen.getByTestId('status-dirty-indicator');

      // Assert 1: Idle properties render lightweight static value pills (0 eager property inputs)
      await expect(widthPill).toBeVisible({ timeout: 10_000 });
      await expect(heightPill).toBeVisible({ timeout: 10_000 });
      await expect(padLeftPill).toBeVisible({ timeout: 10_000 });
      await expect(dirtyIndicator).not.toContainText('存在内存热修改');
      const initialWidthPx = parsePixelWidthFromBounds((await boundsBtn.textContent()) ?? '');
      expect(initialWidthPx).toBeGreaterThan(0);

      // Act & Assert 2: Clicking width pill activates ONLY width input while sibling pills stay static,
      // and Esc cancels edit without mutating device pixels or leaving dirty state
      await widthPill.tap();
      await expect(widthPill).toBeHidden({ timeout: 5_000 });
      await expect(heightPill).toBeVisible();
      await expect(padLeftPill).toBeVisible();
      await desktop.keyboard.press('ControlOrMeta+a');
      for (const ch of '999') {
        await desktop.keyboard.press(ch);
      }
      await desktop.keyboard.press('Escape');
      await expect(widthPill).toBeVisible({ timeout: 5_000 });
      await expect(dirtyIndicator).not.toContainText('存在内存热修改');
      expect(parsePixelWidthFromBounds((await boundsBtn.textContent()) ?? '')).toBe(initialWidthPx);

      // Act & Assert 3: Clicking width pill again and committing explicit px delta updates live device width
      const targetWidthPx = initialWidthPx + 36;
      await widthPill.tap();
      await expect(widthPill).toBeHidden({ timeout: 5_000 });
      await desktop.keyboard.press('ControlOrMeta+a');
      for (const ch of `${targetWidthPx}px`) {
        await desktop.keyboard.press(ch);
      }
      await desktop.keyboard.press('Enter');

      await expect(widthPill).toBeVisible({ timeout: 10_000 });
      await expect(dirtyIndicator).toContainText('存在内存热修改', { timeout: 10_000 });
      await expect
        .poll(async () => parsePixelWidthFromBounds((await boundsBtn.textContent()) ?? ''), {
          timeout: 10_000,
        })
        .toBeGreaterThan(initialWidthPx);

      // Act & Assert 4: Reset-all restores exact original pixel width
      await screen.getByTestId('btn-reset-all').tap();
      await expect(dirtyIndicator).not.toContainText('存在内存热修改', { timeout: 10_000 });
      await expect
        .poll(async () => parsePixelWidthFromBounds((await boundsBtn.textContent()) ?? ''), {
          timeout: 10_000,
        })
        .toBe(initialWidthPx);

      // Assert 5: Switching nodes keeps properties in idle static-pill mode (0 lingering editors)
      await desktop.keyboard.press('ArrowDown');
      await expect(screen.getByTestId('prop-val-width')).toBeVisible({ timeout: 10_000 });
      expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
    });

    test('hides and reuses standalone Network and ADB windows in under 5ms while preserving filter and console state', async ({
      app,
      desktop,
      screen,
      truth,
    }) => {
      // Arrange: connect workspace and open Network window
      await connectWorkspace(app, desktop, screen, truth);
      const mainWin = await desktop.window({ title: 'Android UI Inspector' });
      const netWin = await desktop.waitForWindow(
        () => screen.getByTestId('btn-open-network-window').tap(),
        { timeout: 15_000 },
      );
      expect(await netWin.title()).toContain('网络请求');

      // Populate traffic, pause capture, and activate "仅失败" filter to establish non-default UI state
      const counter = screen.getByTestId('net-status-counter');
      let tries = 0;
      let totalCaptured = 0;
      await expect
        .poll(
          async () => {
            const text = (await counter.textContent()) ?? '';
            const m = text.match(/(\d+)\s*\/\s*(\d+)\s*条/);
            totalCaptured = m ? Number.parseInt(m[2]!, 10) : 0;
            if (totalCaptured < 4 && tries < 3) {
              tries += 1;
              triggerAppNetworkTraffic(
                truth.serial,
                truth.pkg,
                truth.screenWidth,
                truth.screenHeight,
              );
            }
            return totalCaptured;
          },
          { timeout: 25_000, intervals: [500, 1000, 1500] },
        )
        .toBeGreaterThanOrEqual(4);

      await screen.getByTestId('btn-net-pause').tap();
      await expect(screen.getByTestId('net-capture-status')).toContainText('已暂停', {
        timeout: 10_000,
      });
      await screen.getByTestId('btn-net-only-failed').tap();
      await expect
        .poll(
          async () => {
            const text = (await counter.textContent()) ?? '';
            const m = text.match(/(\d+)\s*\/\s*(\d+)\s*条/);
            return m ? Number.parseInt(m[1]!, 10) : totalCaptured;
          },
          { timeout: 10_000 },
        )
        .toBeLessThan(totalCaptured);

      // Act 1: Close Network window via ⌘W (macOS orderOut: hide) and verify AX closed semantics
      await desktop.keyboard.press('ControlOrMeta+w');
      await expect.poll(() => netWin.isClosed(), { timeout: 10_000 }).toBe(true);

      // Act 2: Reopen Network window and verify < 5ms in-process reuse + preserved paused/failed-filter state
      await mainWin.activate();
      const netWinReopened = await desktop.waitForWindow(
        () => screen.getByTestId('btn-open-network-window').tap(),
        { timeout: 10_000 },
      );
      expect(await netWinReopened.title()).toContain('网络请求');
      await expect(screen.getByTestId('net-capture-status')).toContainText('已暂停', {
        timeout: 5_000,
      });
      const reusedCounterText = (await counter.textContent()) ?? '';
      const reusedMatch = reusedCounterText.match(/(\d+)\s*\/\s*(\d+)\s*条/);
      expect(reusedMatch).not.toBeNull();
      expect(Number.parseInt(reusedMatch![1]!, 10)).toBeLessThan(totalCaptured);

      await mainWin.activate();
      const netStatusText = (await screen.getByTestId('status-bar-text').textContent()) ?? '';
      const netMsMatch = netStatusText.match(/已复用网络请求窗口（([\d.]+)\s*ms）/);
      expect(netMsMatch).not.toBeNull();
      const netReopenMs = Number.parseFloat(netMsMatch![1]!);
      console.log(`[WP-09 E2E] Network window reuse latency = ${netReopenMs.toFixed(2)} ms`);
      expect(netReopenMs).toBeLessThan(5.0);

      await netWinReopened.activate();
      await desktop.keyboard.press('ControlOrMeta+w');
      await expect.poll(() => netWinReopened.isClosed(), { timeout: 10_000 }).toBe(true);

      // Act 3: Open ADB window, run `devices` to populate console, hide via ⌘W, reopen and verify < 5ms + preserved output
      await mainWin.activate();
      const adbWin = await desktop.waitForWindow(
        () => screen.getByTestId('btn-open-adb-window').tap(),
        { timeout: 15_000 },
      );
      expect(await adbWin.title()).toContain('ADB 命令中心');
      await screen.getByTestId('adb-cmd-devices').tap();
      await screen.getByTestId('btn-adb-run-form').tap();
      await expect(screen.getByTestId('adb-console-status')).toContainText('exit 0', {
        timeout: 15_000,
      });

      await desktop.keyboard.press('ControlOrMeta+w');
      await expect.poll(() => adbWin.isClosed(), { timeout: 10_000 }).toBe(true);

      await mainWin.activate();
      const adbWinReopened = await desktop.waitForWindow(
        () => screen.getByTestId('btn-open-adb-window').tap(),
        { timeout: 10_000 },
      );
      expect(await adbWinReopened.title()).toContain('ADB 命令中心');
      await expect(screen.getByTestId('adb-console-status')).toContainText('exit 0', {
        timeout: 5_000,
      });

      await mainWin.activate();
      const adbStatusText = (await screen.getByTestId('status-bar-text').textContent()) ?? '';
      const adbMsMatch = adbStatusText.match(/已复用 ADB 命令中心窗口（([\d.]+)\s*ms）/);
      expect(adbMsMatch).not.toBeNull();
      const adbReopenMs = Number.parseFloat(adbMsMatch![1]!);
      console.log(`[WP-09 E2E] ADB window reuse latency = ${adbReopenMs.toFixed(2)} ms`);
      expect(adbReopenMs).toBeLessThan(5.0);

      await adbWinReopened.activate();
      await desktop.keyboard.press('ControlOrMeta+w');
      await expect.poll(() => adbWinReopened.isClosed(), { timeout: 10_000 }).toBe(true);
    });

    test('keeps canvas/tree high-frequency hover, ColorReadoutBadge, and deferred toolbar popovers responsive and unclipped', async ({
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

      // Act 1: Hover phone screen stage and multiple hierarchy tree rows in sequence
      const stage = screen.getByTestId('phone-screen-stage');
      await expect(stage).toBeVisible({ timeout: 10_000 });
      await stage.hover();

      const treeItems = screen.getByRole('treeitem');
      const visibleTreeCount = await treeItems.count();
      expect(visibleTreeCount).toBeGreaterThanOrEqual(3);
      for (let i = 0; i < Math.min(visibleTreeCount, 6); i++) {
        await treeItems.nth(i).hover();
      }

      // Act & Assert 2: Color picker exposes isolated ColorReadoutBadge and exits cleanly on Esc
      const colorPickerBtn = screen.getByTestId('btn-color-picker');
      await colorPickerBtn.tap();
      await expect(colorPickerBtn).toContainText('取色中', { timeout: 5_000 });
      await stage.hover();
      const readoutBadge = screen.getByTestId('color-readout-badge');
      await expect(readoutBadge).toBeVisible({ timeout: 5_000 });
      await desktop.keyboard.press('Escape');
      await expect(colorPickerBtn).not.toContainText('取色中', { timeout: 5_000 });
      await expect(readoutBadge).toBeHidden({ timeout: 5_000 });

      // Act & Assert 3: Deferred popovers inside ToolbarPanel sit cleanly below triggers without clipping
      const ideBtn = screen.getByTestId('btn-ide');
      const idePopover = screen.getByTestId('popover-ide-menu');
      await ideBtn.tap();
      await expect(idePopover).toBeVisible({ timeout: 5_000 });
      const ideBtnBox = (await ideBtn.boundingBox())!;
      const idePopBox = (await idePopover.boundingBox())!;
      expect(idePopBox.y).toBeGreaterThanOrEqual(ideBtnBox.y + ideBtnBox.height - 2);
      expect(idePopBox.height).toBeGreaterThanOrEqual(36);
      await ideBtn.tap();
      await expect(idePopover).toBeHidden({ timeout: 5_000 });

      const sourceBtn = screen.getByTestId('btn-workspace-source-root');
      const sourcePopover = screen.getByTestId('popover-source-menu');
      await sourceBtn.tap();
      await expect(sourcePopover).toBeVisible({ timeout: 5_000 });
      const sourceBtnBox = (await sourceBtn.boundingBox())!;
      const sourcePopBox = (await sourcePopover.boundingBox())!;
      expect(sourcePopBox.y).toBeGreaterThanOrEqual(sourceBtnBox.y + sourceBtnBox.height - 2);
      expect(sourcePopBox.height).toBeGreaterThanOrEqual(36);
      await sourceBtn.tap();
      await expect(sourcePopover).toBeHidden({ timeout: 5_000 });

      const targetBtn = screen.getByTestId('workspace-target-label');
      const procPopover = screen.getByTestId('popover-process-switcher');
      await targetBtn.tap();
      await expect(procPopover).toBeVisible({ timeout: 5_000 });
      const procPopBox = (await procPopover.boundingBox())!;
      expect(procPopBox.height).toBeGreaterThanOrEqual(36);
      await desktop.keyboard.press('Escape');
      await expect(procPopover).toBeHidden({ timeout: 5_000 });

      expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
    });
  },
);
