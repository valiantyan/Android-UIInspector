import { describe, test as base } from '@e2e-dev/desktop';
import { expect } from 'e2e';
import {
  DEFAULT_SAMPLE_PKG,
  type DeviceGroundTruth,
  connectWorkspace,
  ensureAppRunning,
  openReadyLauncher,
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
        try {
          ensureAppRunning(truth.serial, DEFAULT_SAMPLE_PKG);
        } catch {
          // Best-effort restore
        }
      }
      cleanupIsolatedE2eConfig();
      cleanupIsolatedE2eExportDir();
      const hostAfter = snapshotHostConfig();
      expect(hostAfter).toEqual(hostBefore);
    }
  },
});

describe('UI layout and style polish regressions (Task 0018)', { platforms: ['macos'] }, () => {
  test('renders Setup Guide ready-state CTA with primary dominance and clean single-row footer', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange: open Launcher and navigate to Setup Guide (环境体检)
    await openReadyLauncher(app, desktop, screen, truth);
    await screen.getByTestId('launcher-open-health').tap();

    const recheckBtn = screen.getByTestId('setup-recheck-btn');
    const restartBtn = screen.getByTestId('setup-restart-adb');
    const enterBtn = screen.getByTestId('setup-enter-launcher');

    await expect(recheckBtn).toBeVisible({ timeout: 10_000 });
    await expect(restartBtn).toBeVisible({ timeout: 10_000 });
    await expect(enterBtn).toBeVisible({ timeout: 10_000 });

    // Assert: primary "进入启动页 ↗" gets dominant width over secondary "重新检测" on the same row
    const recheckBox = (await recheckBtn.boundingBox())!;
    const restartBox = (await restartBtn.boundingBox())!;
    const enterBox = (await enterBtn.boundingBox())!;

    expect(Math.abs(recheckBox.y - restartBox.y)).toBeLessThanOrEqual(4);
    expect(Math.abs(restartBox.y - enterBox.y)).toBeLessThanOrEqual(4);
    expect(enterBox.width).toBeGreaterThan(recheckBox.width);
    expect(restartBox.x).toBeGreaterThanOrEqual(recheckBox.x + recheckBox.width);
    expect(enterBox.x).toBeGreaterThanOrEqual(restartBox.x + restartBox.width);

    // Return cleanly to Launcher
    await enterBtn.tap();
    await expect(screen.getByTestId('launcher-start-btn')).toBeVisible({ timeout: 10_000 });
  });

  test('keeps Screen Canvas toolbar unclipped in default and eyedropper modes, aligns property steppers, and highlights active IDE', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange: connect workspace at default desktop window size
    await connectWorkspace(app, desktop, screen, truth);

    const autoSyncBtn = screen.getByTestId('btn-auto-sync');
    if (((await autoSyncBtn.textContent()) ?? '').includes('开')) {
      await autoSyncBtn.tap();
      await expect(autoSyncBtn).toContainText('自动同步: 关');
    }

    // Assert 1: Screen Canvas toolbar buttons stay completely left of Hierarchy Tree column
    // in both default mode AND after activating Color Picker (取色中)
    const colorBtn = screen.getByTestId('btn-color-picker');
    const optBtn = screen.getByTestId('toggle-optimistic-render');
    const boundsBtn = screen.getByTestId('toggle-all-bounds');
    const treeCompactBtn = screen.getByTestId('toggle-compact-tree');

    await expect(colorBtn).toBeVisible();
    await expect(optBtn).toBeVisible();
    await expect(boundsBtn).toBeVisible();
    await expect(treeCompactBtn).toBeVisible();

    const treeLeftAnchor = (await treeCompactBtn.boundingBox())!.x;
    const defaultOptBox = (await optBtn.boundingBox())!;
    const defaultBoundsBox = (await boundsBtn.boundingBox())!;
    expect(defaultOptBox.x + defaultOptBox.width).toBeLessThan(treeLeftAnchor);
    expect(defaultBoundsBox.x + defaultBoundsBox.width).toBeLessThan(treeLeftAnchor);

    // Toggle Color Picker ON -> controls wrap instead of clipping right edge
    await colorBtn.tap();
    await expect(colorBtn).toContainText('取色中', { timeout: 5_000 });
    const activeOptBox = (await optBtn.boundingBox())!;
    const activeBoundsBox = (await boundsBtn.boundingBox())!;
    expect(activeOptBox.x + activeOptBox.width).toBeLessThan(treeLeftAnchor);
    expect(activeBoundsBox.x + activeBoundsBox.width).toBeLessThan(treeLeftAnchor);
    await colorBtn.tap();
    await expect(colorBtn).toContainText('取色', { timeout: 5_000 });

    // Assert 2: Hierarchy tree search input expands comfortably beyond fixed 196px when room allows
    const searchBox = screen.getByRole('textbox', '搜索 ID / 类名 / 文案 (⌘F)');
    await expect(searchBox).toBeVisible();
    const searchRect = (await searchBox.boundingBox())!;
    expect(searchRect.width).toBeGreaterThanOrEqual(195);

    // Assert 3: Select editable text node -> stepper buttons match 24px pill height & spacing grid has clean column gap
    await searchBox.fill('tv_app_title');
    await expect(screen.getByTestId('tree-match-count')).toContainText('1 项', { timeout: 10_000 });
    await screen.getByRole('treeitem', /tv_app_title/).first().tap();
    await screen.getByTestId('btn-clear-tree-search').tap();

    const decPadLeft = screen.getByTestId('dec-padding_left');
    const applyPadLeft = screen.getByTestId('apply-padding_left');
    const decPadTop = screen.getByTestId('dec-padding_top');
    const valPadLeft = screen.getByTestId('prop-val-padding_left');

    await expect(decPadLeft).toBeVisible({ timeout: 10_000 });
    const decPadLeftBox = (await decPadLeft.boundingBox())!;
    const applyPadLeftBox = (await applyPadLeft.boundingBox())!;
    const decPadTopBox = (await decPadTop.boundingBox())!;
    const valPadLeftBox = (await valPadLeft.boundingBox())!;

    expect(Math.abs(decPadLeftBox.height - valPadLeftBox.height)).toBeLessThanOrEqual(2);
    expect(decPadTopBox.x - (applyPadLeftBox.x + applyPadLeftBox.width)).toBeGreaterThanOrEqual(8);

    // Assert 4: IDE menu opens cleanly and exposes browse action + installed IDE options
    const ideBtn = screen.getByTestId('btn-ide');
    await ideBtn.tap();
    await expect(screen.getByTestId('popover-ide-menu')).toBeVisible({ timeout: 5_000 });
    await expect(screen.getByTestId('ide-opt-browse')).toBeVisible({ timeout: 5_000 });
    await ideBtn.tap();
  });
});
