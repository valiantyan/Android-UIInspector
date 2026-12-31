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
  'WP-13 <1ms optimistic canvas overlay, debounced dirty-rect tail calibration, and sync fallback toggle',
  { platforms: ['macos'] },
  () => {
    test('rapid stepper nudges calibrate via dirty-rect tail sync, clear overlay, support sync-mode fallback toggle, and reset cleanly', async ({
      app,
      desktop,
      screen,
      truth,
    }) => {
      await connectWorkspace(app, desktop, screen, truth);
      const autoSyncBtn = screen.getByTestId('btn-auto-sync');
      if (((await autoSyncBtn.textContent()) ?? '').includes('开')) {
        await autoSyncBtn.tap();
        await expect(autoSyncBtn).toContainText('自动同步: 关', { timeout: 10_000 });
      }

      const optToggle = screen.getByTestId('toggle-optimistic-render');
      const statusBar = screen.getByTestId('status-bar-text');
      await expect(optToggle).toBeVisible({ timeout: 10_000 });

      // Select `tv_app_title` for deterministic numeric stepper mutations
      const searchBox = screen.getByRole('textbox', '搜索 ID / 类名 / 文案 (⌘F)');
      await searchBox.fill('tv_app_title');
      await expect(screen.getByTestId('tree-match-count')).toContainText('1 项', {
        timeout: 10_000,
      });
      await desktop.keyboard.press('Enter');
      await desktop.keyboard.press('Escape');
      await expect(screen.getByTestId('tree-match-count')).toBeHidden({ timeout: 10_000 });

      const boundsBtn = screen.getByTestId('copy-node-bounds');
      const dirtyIndicator = screen.getByTestId('status-dirty-indicator');
      const incWidthBtn = screen.getByTestId('inc-width');
      const incPadLeftBtn = screen.getByTestId('inc-padding_left');

      await expect(incWidthBtn).toBeVisible({ timeout: 10_000 });
      await expect(incPadLeftBtn).toBeVisible({ timeout: 10_000 });
      await expect(dirtyIndicator).not.toContainText('存在内存热修改');
      const initialWidthPx = parsePixelWidthFromBounds((await boundsBtn.textContent()) ?? '');
      expect(initialWidthPx).toBeGreaterThan(0);

      // Act 1: Rapidly tap `+` 3 times under optimistic preview (lightweight SetProperty(await_frame=false)
      // + 100ms debounced dirty-rect calibration) and verify live bounds converge & overlay clears
      await incWidthBtn.tap();
      await incWidthBtn.tap();
      await incWidthBtn.tap();
      await expect(dirtyIndicator).toContainText('存在内存热修改', { timeout: 10_000 });
      await expect
        .poll(async () => parsePixelWidthFromBounds((await boundsBtn.textContent()) ?? ''), {
          timeout: 10_000,
        })
        .toBeGreaterThan(initialWidthPx);
      await expect(screen.getByTestId('optimistic-canvas-overlay')).toBeHidden({
        timeout: 10_000,
      });

      // Act 2: Nudge padding_left in optimistic mode and verify reset-all restores exact baseline
      await incPadLeftBtn.tap();
      await expect(dirtyIndicator).toContainText('存在内存热修改', { timeout: 10_000 });
      await screen.getByTestId('btn-reset-all').tap();
      await expect(dirtyIndicator).not.toContainText('存在内存热修改', { timeout: 10_000 });
      await expect
        .poll(async () => parsePixelWidthFromBounds((await boundsBtn.textContent()) ?? ''), {
          timeout: 10_000,
        })
        .toBe(initialWidthPx);

      // Act 3: Toggle 1-click fallback to synchronous calibration mode and verify edits still succeed
      await optToggle.tap();
      await expect(statusBar).toContainText('已切换为同步校准模式', { timeout: 5_000 });
      await incWidthBtn.tap();
      await expect(dirtyIndicator).toContainText('存在内存热修改', { timeout: 10_000 });
      await expect
        .poll(async () => parsePixelWidthFromBounds((await boundsBtn.textContent()) ?? ''), {
          timeout: 10_000,
        })
        .toBeGreaterThan(initialWidthPx);

      await screen.getByTestId('btn-reset-all').tap();
      await expect(dirtyIndicator).not.toContainText('存在内存热修改', { timeout: 10_000 });
      await expect
        .poll(async () => parsePixelWidthFromBounds((await boundsBtn.textContent()) ?? ''), {
          timeout: 10_000,
        })
        .toBe(initialWidthPx);

      // Restore optimistic rendering mode
      await optToggle.tap();
      await expect(statusBar).toContainText('已开启 <1ms 乐观预览叠加层', { timeout: 5_000 });

      expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
    });
  },
);
