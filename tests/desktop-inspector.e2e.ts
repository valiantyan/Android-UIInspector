import { describe, test as base } from '@e2e-dev/desktop';
import { expect } from 'e2e';
import {
  DEFAULT_SAMPLE_PKG,
  type DeviceGroundTruth,
  connectWorkspace,
  hasAgentSocket,
  openReadyLauncher,
  parsePixelWidthFromBounds,
  readPid,
  readTargetPssKb,
  resolveDeviceGroundTruth,
  sampleHostRssKb,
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
    try {
      const truth = resolveDeviceGroundTruth();
      expect(truth.serial.length).toBeGreaterThan(0);
      expect(truth.model.length).toBeGreaterThan(0);
      expect(truth.pid).toBeGreaterThan(0);
      expect(truth.screenWidth).toBeGreaterThan(0);
      expect(truth.screenHeight).toBeGreaterThan(0);
      await use(truth);
    } finally {
      cleanupIsolatedE2eConfig();
      cleanupIsolatedE2eExportDir();
      const hostAfter = snapshotHostConfig();
      expect(hostAfter).toEqual(hostBefore);
    }
  },
});

describe('Android UI Inspector desktop app', { platforms: ['macos'] }, () => {
  test('discovers online Android device and running debuggable app matching ADB ground truth', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange & Act
    const { devBtn, procBtn } = await openReadyLauncher(app, desktop, screen, truth);

    // Assert: matched by exact serial & package name rather than hardcoded index 0
    await expect(devBtn).toContainText(truth.model);
    await expect(devBtn).toContainText(truth.serial);
    await expect(devBtn).toContainText(truth.abi);
    await expect(devBtn).toContainText(`API ${truth.apiLevel}`);

    await expect(procBtn).toContainText(truth.pkg);
    await expect(procBtn).toContainText(`PID ${truth.pid}`);

    await expect(screen.getByTestId('launcher-proc-count')).toContainText('个可调试应用');
    await expect(screen.getByTestId('launcher-start-btn')).toContainText('开始调试');
  });

  test('starts debugging from launcher via Enter shortcut immediately after launch', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await openReadyLauncher(app, desktop, screen, truth);

    // Act
    await desktop.keyboard.press('Enter');

    // Assert
    await expect(screen.getByTestId('workspace-mode-badge')).toContainText('探针已挂载', {
      timeout: 20_000,
    });
    await expect(screen.getByTestId('workspace-target-label')).toContainText(truth.pkg);
    await expect(screen.getByTestId('workspace-target-label')).toContainText(`PID ${truth.pid}`);
    await expect(screen.getByTestId('phone-screen-stage')).toBeVisible();
    expect(hasAgentSocket(truth.serial, truth.pid)).toBe(true);
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
  });

  test('connects via launcher start button, attaches JVMTI probe, and renders phone detail workspace panels', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange & Act
    await connectWorkspace(app, desktop, screen, truth);

    // Assert
    await expect(screen.getByTestId('workspace-mode-badge')).toContainText('探针已挂载');
    await expect(screen.getByTestId('workspace-target-label')).toContainText(truth.model);
    await expect(screen.getByTestId('workspace-target-label')).toContainText(truth.pkg);
    await expect(screen.getByTestId('workspace-target-label')).toContainText(`PID ${truth.pid}`);
    await expect(screen.getByTestId('phone-screen-stage')).toContainText(
      `${truth.screenWidth}x${truth.screenHeight}`,
    );
    await expect(screen.getByTestId('page-badge-0')).toBeVisible();
    await expect(screen.getByTestId('btn-workspace-source-root')).toBeVisible();
    await expect(screen.getByTestId('btn-ide')).toBeVisible();
    await expect(screen.getByTestId('copy-node-class')).toBeVisible();
    await expect(screen.getByTestId('copy-node-bounds')).toContainText('dp');
    await expect(screen.getByTestId('btn-jump-code')).toBeVisible();
    await expect(screen.getByTestId('btn-jump-class')).toBeVisible();
    await expect(screen.getByTestId('status-bar-text')).toContainText(
      /探针自动挂载成功|已同步 \d+ 个窗口快照/,
      { timeout: 10_000 },
    );
    expect(hasAgentSocket(truth.serial, truth.pid)).toBe(true);
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
  });

  test('picks a node by clicking phone screenshot canvas and updates property inspector details', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await connectWorkspace(app, desktop, screen, truth);
    const autoSyncBtn = screen.getByTestId('btn-auto-sync');
    const wasAutoSyncOn = ((await autoSyncBtn.textContent()) ?? '').includes('开');
    try {
      if (wasAutoSyncOn) {
        await autoSyncBtn.tap();
        await expect(autoSyncBtn).toContainText('自动同步: 关');
      }
      await expect(screen.getByTestId('btn-refresh-snap')).toContainText('刷新 (⌘R)', {
        timeout: 10_000,
      });
      const stage = screen.getByTestId('phone-screen-stage');
      const box = await stage.boundingBox();
      expect(box).not.toBeNull();
      expect(box!.width).toBeGreaterThan(100);
      expect(box!.height).toBeGreaterThan(200);

      // Act
      await screen.tapAt({
        x: Math.round(box!.x + box!.width * 0.5),
        y: Math.round(box!.y + box!.height * 0.5),
      });

      // Assert
      await expect(screen.getByTestId('status-bar-text')).toContainText('画面拾取', {
        timeout: 10_000,
      });
      await expect(screen.getByTestId('status-bar-text')).toContainText('→ 节点 #');
      await expect(screen.getByTestId('copy-node-class')).toBeVisible();
      await expect(screen.getByTestId('copy-node-bounds')).toContainText('px');
      expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
    } finally {
      if (wasAutoSyncOn) {
        await autoSyncBtn.tap();
        await expect(autoSyncBtn).toContainText('自动同步: 开');
      }
    }
  });

  test('navigates hierarchy tree via keyboard arrows, verifies selection actually changes, and copies node metadata', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await connectWorkspace(app, desktop, screen, truth);
    const classBtn = screen.getByTestId('copy-node-class');
    const boundsBtn = screen.getByTestId('copy-node-bounds');
    const statusBar = screen.getByTestId('status-bar-text');

    const snapshotNodeSignature = async (): Promise<string> => {
      const cls = ((await classBtn.textContent()) ?? '').trim();
      const bnd = ((await boundsBtn.textContent()) ?? '').trim();
      const idEl = screen.getByTestId('copy-node-id');
      const resId = (await idEl.isVisible()) ? ((await idEl.textContent()) ?? '').trim() : '';
      return `${cls}|${bnd}|${resId}`;
    };

    const initialSig = await snapshotNodeSignature();

    // Act 1: Navigate down repeatedly (starting from top node) until selection changes, then assert
    await desktop.keyboard.press('ArrowDown');
    let afterDownSig = await snapshotNodeSignature();
    if (afterDownSig === initialSig) {
      await desktop.keyboard.press('ArrowUp');
      afterDownSig = await snapshotNodeSignature();
    }
    expect(afterDownSig).not.toBe(initialSig);

    // Copy class and assert confirmation reflects selected node
    await classBtn.tap();
    await expect(statusBar).toContainText('已复制类名:', { timeout: 10_000 });

    // Act 2: Navigate opposite direction back to initial selection and copy bounds
    await desktop.keyboard.press('ArrowUp');
    const afterUpSig = await snapshotNodeSignature();
    expect(afterUpSig).not.toBe(afterDownSig);
    await boundsBtn.tap();
    await expect(statusBar).toContainText('已复制尺寸坐标:', { timeout: 10_000 });
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
  });

  test('toggles bounds overlay, tree filter chips with real tree assertions, auto-sync, manual refresh, and ADB log drawer', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await connectWorkspace(app, desktop, screen, truth);
    const searchBox = screen.getByRole('textbox', '搜索 ID / 类名 / 文案 (⌘F)');
    const matchCount = screen.getByTestId('tree-match-count');

    const parseMatchCount = async (): Promise<number> => {
      const txt = ((await matchCount.textContent()) ?? '').trim();
      const m = txt.match(/(\d+)\s*项/);
      if (!m) {
        throw new Error(`Unable to parse match count from '${txt}'`);
      }
      return Number.parseInt(m[1]!, 10);
    };

    // Act & Assert 1: All-bounds overlay toggle
    const boundsBtn = screen.getByTestId('toggle-all-bounds');
    const initialBounds = (await boundsBtn.textContent()) ?? '';
    const toggledBounds = initialBounds.includes('开') ? '全部边框: 关' : '全部边框: 开';
    const restoredBounds = initialBounds.includes('开') ? '全部边框: 开' : '全部边框: 关';
    await boundsBtn.tap();
    await expect(boundsBtn).toContainText(toggledBounds);
    await boundsBtn.tap();
    await expect(boundsBtn).toContainText(restoredBounds);

    // Act & Assert 2: toggle-compact-tree genuinely hides/reveals system `DecorView` above android:id/content
    await searchBox.fill('DecorView');
    await expect(matchCount).toContainText('0 项', { timeout: 10_000 });
    await screen.getByTestId('toggle-compact-tree').tap();
    await expect.poll(parseMatchCount, { timeout: 10_000 }).toBeGreaterThanOrEqual(1);
    await screen.getByTestId('toggle-compact-tree').tap();
    await expect(matchCount).toContainText('0 项', { timeout: 10_000 });

    // Act & Assert 3: toggle-hide-invisible must genuinely filter out `hidden_debug_marker` (visibility=gone)
    if (truth.pkg === DEFAULT_SAMPLE_PKG) {
      await searchBox.fill('hidden_debug_marker');
      await expect(matchCount).toContainText('1 项', { timeout: 10_000 });
      await screen.getByTestId('toggle-hide-invisible').tap();
      await expect(matchCount).toContainText('0 项', { timeout: 10_000 });
      await screen.getByTestId('toggle-hide-invisible').tap();
      await expect(matchCount).toContainText('1 项', { timeout: 10_000 });
    } else {
      await searchBox.fill('View');
      await expect(matchCount).toContainText('项', { timeout: 10_000 });
      const beforeInvisible = await parseMatchCount();
      await screen.getByTestId('toggle-hide-invisible').tap();
      await expect.poll(parseMatchCount, { timeout: 10_000 }).toBeLessThanOrEqual(beforeInvisible);
      await screen.getByTestId('toggle-hide-invisible').tap();
      await expect.poll(parseMatchCount, { timeout: 10_000 }).toBe(beforeInvisible);
    }
    await screen.getByTestId('btn-clear-tree-search').tap();
    await expect(matchCount).toBeHidden();

    // Act & Assert 4: Auto-sync toggle
    const autoSyncBtn = screen.getByTestId('btn-auto-sync');
    await expect(autoSyncBtn).toContainText('自动同步: 开');
    await autoSyncBtn.tap();
    await expect(autoSyncBtn).toContainText('自动同步: 关');
    await autoSyncBtn.tap();
    await expect(autoSyncBtn).toContainText('自动同步: 开');

    // Act & Assert 5: Manual snapshot refresh
    await screen.getByTestId('btn-refresh-snap').tap();
    await expect(screen.getByTestId('status-bar-text')).toContainText('个窗口快照', {
      timeout: 15_000,
    });

    // Act & Assert 6: ADB log drawer open via button and close via Esc shortcut
    await screen.getByTestId('btn-toggle-adb-logs').tap();
    await expect(screen.getByTestId('adb-log-drawer-header')).toBeVisible();
    await desktop.keyboard.press('Escape');
    await expect(screen.getByTestId('adb-log-drawer-header')).toBeHidden();
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
  });

  test('filters hierarchy tree via search input and Cmd+F / Esc shortcuts', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await connectWorkspace(app, desktop, screen, truth);
    const searchBox = screen.getByRole('textbox', '搜索 ID / 类名 / 文案 (⌘F)');

    // Act 1: Filter tree through textbox locator
    await searchBox.fill('TextView');

    // Assert 1: Match counter and clear button appear with non-zero matches
    await expect(screen.getByTestId('tree-match-count')).toContainText(/[1-9]\d*\s*项/, {
      timeout: 10_000,
    });
    await expect(screen.getByTestId('btn-clear-tree-search')).toBeVisible();

    // Act 2: Clear filter via clear button
    await screen.getByTestId('btn-clear-tree-search').tap();

    // Assert 2: Filter counter disappears
    await expect(screen.getByTestId('tree-match-count')).toBeHidden();
    await expect(screen.getByTestId('btn-clear-tree-search')).toBeHidden();

    // Act 3: Focus search via Cmd+F shortcut, enter query via key presses, then clear with Escape
    await desktop.keyboard.press('ControlOrMeta+f');
    for (const ch of ['v', 'i', 'e', 'w']) {
      await desktop.keyboard.press(ch);
    }

    // Assert 3: Cmd+F focused input received keys and Escape clears the filter
    await expect(screen.getByTestId('tree-match-count')).toContainText(/[1-9]\d*\s*项/, {
      timeout: 10_000,
    });
    await desktop.keyboard.press('Escape');
    await expect(screen.getByTestId('tree-match-count')).toBeHidden();
  });

  test('hot-edits numeric width live with verified pixel delta and restores via single-node reset and reset-all', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange: pick a concrete editable child View (e.g., `tv_app_title` on sample-app)
    await connectWorkspace(app, desktop, screen, truth);
    const autoSyncBtn = screen.getByTestId('btn-auto-sync');
    if (((await autoSyncBtn.textContent()) ?? '').includes('开')) {
      await autoSyncBtn.tap();
      await expect(autoSyncBtn).toContainText('自动同步: 关');
    }

    if (truth.pkg === DEFAULT_SAMPLE_PKG) {
      const searchBox = screen.getByRole('textbox', '搜索 ID / 类名 / 文案 (⌘F)');
      await searchBox.fill('tv_app_title');
      await expect(screen.getByTestId('tree-match-count')).toContainText('1 项', { timeout: 10_000 });
      await screen.getByRole('treeitem', /tv_app_title/).first().tap();
      await screen.getByTestId('btn-clear-tree-search').tap();
    } else {
      const selectedClass = (await screen.getByTestId('copy-node-class').textContent()) ?? '';
      if (selectedClass.includes('DecorView')) {
        await desktop.keyboard.press('ArrowDown');
      }
    }

    const dirtyIndicator = screen.getByTestId('status-dirty-indicator');
    const boundsBtn = screen.getByTestId('copy-node-bounds');
    const incWidth = screen.getByTestId('inc-width');
    await expect(dirtyIndicator).not.toContainText('存在内存热修改');
    await expect(incWidth).toBeVisible({ timeout: 10_000 });

    const initialBounds = (await boundsBtn.textContent()) ?? '';
    const initialWidthPx = parsePixelWidthFromBounds(initialBounds);

    // Act & Assert 1: Hot-edit width -> pixel width genuinely increases, then single-node reset restores exact original width
    await incWidth.tap();
    await expect(dirtyIndicator).toContainText('存在内存热修改', { timeout: 10_000 });
    await expect
      .poll(async () => parsePixelWidthFromBounds((await boundsBtn.textContent()) ?? ''), {
        timeout: 10_000,
      })
      .toBeGreaterThan(initialWidthPx);

    await screen.getByTestId('btn-reset-node').tap();
    await expect(dirtyIndicator).not.toContainText('存在内存热修改', { timeout: 10_000 });
    await expect
      .poll(async () => parsePixelWidthFromBounds((await boundsBtn.textContent()) ?? ''), {
        timeout: 10_000,
      })
      .toBe(initialWidthPx);

    // Act & Assert 2: Hot-edit again -> reset-all restores exact original width
    await incWidth.tap();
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
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
  });

  test('returns to launcher and reconnects same PID reusing existing JVMTI probe without crashing target app', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await connectWorkspace(app, desktop, screen, truth);

    // Act & Assert 1: Toggle dp <-> px unit display
    const unitBtn = screen.getByTestId('btn-toggle-unit');
    const initialUnit = (await unitBtn.textContent()) ?? '';
    const toggledUnit = initialUnit.includes('dp') ? '当前单位 px' : '当前单位 dp';
    const restoredUnit = initialUnit.includes('dp') ? '当前单位 dp' : '当前单位 px';
    await unitBtn.tap();
    await expect(unitBtn).toContainText(toggledUnit);
    await unitBtn.tap();
    await expect(unitBtn).toContainText(restoredUnit);

    await screen.getByTestId('btn-back-launcher').tap();
    await expect(screen.getByTestId('launcher-start-btn')).toContainText('开始调试', {
      timeout: 15_000,
    });
    await screen.getByTestId('launcher-start-btn').tap();

    // Assert
    await expect(screen.getByTestId('workspace-mode-badge')).toContainText('探针已挂载', {
      timeout: 20_000,
    });
    await expect(screen.getByTestId('workspace-target-label')).toContainText(`PID ${truth.pid}`);
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
    expect(hasAgentSocket(truth.serial, truth.pid)).toBe(true);
  });

  test('opens toolbar popovers above sibling rows and workspace panels, switches cleanly, and dismisses on re-click or outside click', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await connectWorkspace(app, desktop, screen, truth);
    const ideBtn = screen.getByTestId('btn-ide');
    const sourceBtn = screen.getByTestId('btn-workspace-source-root');
    const targetBtn = screen.getByTestId('workspace-target-label');
    const statusBar = screen.getByTestId('status-bar-text');
    const idePopover = screen.getByTestId('popover-ide-menu');
    const sourcePopover = screen.getByTestId('popover-source-menu');
    const procPopover = screen.getByTestId('popover-process-switcher');

    const statusBarBox = await statusBar.boundingBox();
    expect(statusBarBox).not.toBeNull();
    const outsidePoint = {
      x: Math.round(statusBarBox!.x + statusBarBox!.width * 0.5),
      y: Math.round(statusBarBox!.y + statusBarBox!.height * 0.5),
    };

    // Act & Assert 1: Open IDE menu
    await ideBtn.tap();
    await expect(idePopover).toBeVisible();
    await expect(screen.getByTestId('ide-opt-browse')).toBeVisible();
    const ideBtnBox = await ideBtn.boundingBox();
    const idePopBox = await idePopover.boundingBox();
    expect(ideBtnBox).not.toBeNull();
    expect(idePopBox).not.toBeNull();
    expect(idePopBox!.y).toBeGreaterThanOrEqual(ideBtnBox!.y + ideBtnBox!.height);

    const ideOpt0 = screen.getByTestId('ide-opt-0');
    if (await ideOpt0.isVisible()) {
      await ideOpt0.tap();
      await expect(idePopover).toBeHidden();
      await expect(sourcePopover).toBeHidden();
      await expect(screen.getByTestId('status-bar-text')).toContainText('代码跳转 IDE 已设为');
    } else {
      await ideBtn.tap();
      await expect(idePopover).toBeHidden();
    }

    // Act & Assert 2: Re-clicking an open trigger closes its popover
    await ideBtn.tap();
    await expect(idePopover).toBeVisible();
    await ideBtn.tap();
    await expect(idePopover).toBeHidden();

    // Act & Assert 3: Switching popovers + outside click dismissal
    await ideBtn.tap();
    await expect(idePopover).toBeVisible();
    await targetBtn.tap();
    await expect(idePopover).toBeHidden();
    await expect(procPopover).toBeVisible();
    await screen.tapAt(outsidePoint);
    await expect(procPopover).toBeHidden();

    // Act & Assert 4: Source directory popover
    await sourceBtn.tap();
    await expect(sourcePopover).toBeVisible();
    await expect(screen.getByTestId('src-menu-pick')).toBeVisible();
    const sourceBtnBox = await sourceBtn.boundingBox();
    const sourcePopBox = await sourcePopover.boundingBox();
    expect(sourceBtnBox).not.toBeNull();
    expect(sourcePopBox).not.toBeNull();
    expect(sourcePopBox!.y).toBeGreaterThanOrEqual(sourceBtnBox!.y + sourceBtnBox!.height);
    await screen.tapAt(outsidePoint);
    await expect(sourcePopover).toBeHidden();
  });

  test('toggles Apple Liquid Glass dark and light themes from launcher and workspace', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await openReadyLauncher(app, desktop, screen, truth);
    const themeBtn = screen.getByTestId('btn-toggle-theme');
    await expect(themeBtn).toBeVisible();
    const initialLabel = (await themeBtn.textContent()) ?? '';
    const toggledLabel = initialLabel.includes('浅色') ? '深色' : '浅色';

    // Act & Assert 1: Toggle theme on Launcher
    await themeBtn.tap();
    await expect(themeBtn).toContainText(toggledLabel);

    // Act & Assert 2: Enter Workspace and verify toggled theme persists and toggles back
    await screen.getByTestId('launcher-start-btn').tap();
    await expect(screen.getByTestId('workspace-mode-badge')).toContainText('探针已挂载', {
      timeout: 20_000,
    });
    const wsThemeBtn = screen.getByTestId('btn-toggle-theme');
    await expect(wsThemeBtn).toContainText(toggledLabel);
    await wsThemeBtn.tap();
    await expect(wsThemeBtn).toContainText(initialLabel.includes('浅色') ? '浅色' : '深色');
  });

  test('stays fast and leak-free across repeated refreshes with strict target PSS and host RSS checks', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange: strict readTargetPssKb throws on parse failure (never silently returns 0)
    const pssBefore = readTargetPssKb(truth.serial, truth.pkg);
    await openReadyLauncher(app, desktop, screen, truth);
    const hostRssBefore = sampleHostRssKb();
    const tConnect0 = Date.now();
    await screen.getByTestId('launcher-start-btn').tap();
    await expect(screen.getByTestId('workspace-mode-badge')).toContainText('探针已挂载', {
      timeout: 20_000,
    });
    await expect(screen.getByTestId('phone-screen-stage')).toBeVisible({ timeout: 10_000 });
    const connectMs = Date.now() - tConnect0;

    const autoSyncBtn = screen.getByTestId('btn-auto-sync');
    const wasAutoSyncOn = ((await autoSyncBtn.textContent()) ?? '').includes('开');
    const refreshBtn = screen.getByTestId('btn-refresh-snap');
    const statusBar = screen.getByTestId('status-bar-text');
    const refreshTimesMs: number[] = [];
    let filterMs = 0;
    try {
      if (wasAutoSyncOn) {
        await autoSyncBtn.tap();
        await expect(autoSyncBtn).toContainText('自动同步: 关');
      }
      for (let i = 0; i < 5; i++) {
        await expect(refreshBtn).toContainText('刷新 (⌘R)', { timeout: 10_000 });
        const t0 = Date.now();
        await refreshBtn.tap();
        await expect(refreshBtn).not.toContainText('刷新中', { timeout: 10_000 });
        await expect(statusBar).toContainText('个窗口快照', { timeout: 10_000 });
        refreshTimesMs.push(Date.now() - t0);
      }
      refreshTimesMs.sort((a, b) => a - b);

      const searchBox = screen.getByRole('textbox', '搜索 ID / 类名 / 文案 (⌘F)');
      const tFilter0 = Date.now();
      await searchBox.fill('TextView');
      await expect(screen.getByTestId('tree-match-count')).toContainText(/[1-9]\d*\s*项/, {
        timeout: 10_000,
      });
      filterMs = Date.now() - tFilter0;
      await desktop.keyboard.press('Escape');
      await expect(screen.getByTestId('tree-match-count')).toBeHidden();
    } finally {
      if (wasAutoSyncOn) {
        await autoSyncBtn.tap();
        await expect(autoSyncBtn).toContainText('自动同步: 开');
      }
    }
    const medianRefreshMs = refreshTimesMs[Math.floor(refreshTimesMs.length / 2)]!;

    // Assert: latency bounds, live target PID, strict target PSS growth, and host RSS sampling
    const pssAfter = readTargetPssKb(truth.serial, truth.pkg);
    const hostRssAfter = sampleHostRssKb();
    const hostRssDeltaKb = hostRssAfter.rssKb - hostRssBefore.rssKb;
    console.log(
      `[Perf E2E] connect=${connectMs}ms, 5x refresh=[${refreshTimesMs.join(',')}]ms (median=${medianRefreshMs}ms), filter=${filterMs}ms, target_pss=${pssBefore}KB->${pssAfter}KB, host_rss=${hostRssBefore.rssKb}KB->${hostRssAfter.rssKb}KB (delta=${hostRssDeltaKb}KB)`,
    );
    expect(pssBefore).toBeGreaterThan(0);
    expect(pssAfter).toBeGreaterThan(0);
    expect(hostRssBefore.rssKb).toBeGreaterThan(0);
    expect(hostRssAfter.rssKb).toBeGreaterThan(0);
    expect(connectMs).toBeLessThan(8_000);
    expect(medianRefreshMs).toBeLessThan(2_500);
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
    expect(pssAfter - pssBefore).toBeLessThan(80_000);
    expect(hostRssDeltaKb).toBeLessThan(250_000);
  });
});
