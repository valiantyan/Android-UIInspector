import { execFileSync } from 'node:child_process';
import { describe, test as base } from '@e2e-dev/desktop';
import { expect } from 'e2e';
import {
  cleanupIsolatedE2eConfig,
  resetIsolatedE2eConfig,
  snapshotHostConfig,
} from './isolated-config.ts';

interface DeviceGroundTruth {
  readonly serial: string;
  readonly model: string;
  readonly abi: string;
  readonly apiLevel: string;
  readonly pkg: string;
  readonly pid: number;
  readonly screenWidth: number;
  readonly screenHeight: number;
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

function hasAgentSocket(serial: string, pid: number): boolean {
  return runAdb(['-s', serial, 'shell', 'cat', '/proc/net/unix']).includes(`@aui_${pid}`);
}

function parseDisplaySize(serial: string): { width: number; height: number } {
  const out = runAdb(['-s', serial, 'shell', 'wm', 'size']);
  const match = out.match(/Override size:\s*(\d+)x(\d+)/) ?? out.match(/Physical size:\s*(\d+)x(\d+)/);
  if (!match) {
    throw new Error(`Unable to parse display size from adb wm size: ${out}`);
  }
  return {
    width: Number.parseInt(match[1], 10),
    height: Number.parseInt(match[2], 10),
  };
}

function resolveGroundTruth(): DeviceGroundTruth {
  const devicesOut = runAdb(['devices', '-l']);
  const onlineLine = devicesOut
    .split('\n')
    .slice(1)
    .map((line) => line.trim())
    .find((line) => line.length > 0 && /\sdevice(\s|$)/.test(line));
  if (!onlineLine) {
    throw new Error(`No online ADB device connected:\n${devicesOut}`);
  }
  const serial = onlineLine.split(/\s+/)[0]!;
  // Match `adb devices -l` normalization where underscores in model names become spaces
  const model = runAdb(['-s', serial, 'shell', 'getprop', 'ro.product.model']).replace(/_/g, ' ');
  const abi = runAdb(['-s', serial, 'shell', 'getprop', 'ro.product.cpu.abi']);
  const apiLevel = runAdb(['-s', serial, 'shell', 'getprop', 'ro.build.version.sdk']);
  const pkg = process.env.AUI_E2E_PKG ?? 'com.example.app.wsdebug';
  const { width, height } = parseDisplaySize(serial);

  let pid = readPid(serial, pkg);
  if (pid === null) {
    runAdb(['-s', serial, 'shell', 'monkey', '-p', pkg, '-c', 'android.intent.category.LAUNCHER', '1']);
    pid = readPid(serial, pkg);
  }
  if (pid === null) {
    throw new Error(`Target debuggable app ${pkg} is not running on ${serial}`);
  }

  return {
    serial,
    model,
    abi,
    apiLevel,
    pkg,
    pid,
    screenWidth: width,
    screenHeight: height,
  };
}

const test = base.extend<{ truth: DeviceGroundTruth }>({
  truth: async ({}, use) => {
    const hostBefore = snapshotHostConfig();
    resetIsolatedE2eConfig();
    try {
      const truth = resolveGroundTruth();
      expect(truth.serial.length).toBeGreaterThan(0);
      expect(truth.model.length).toBeGreaterThan(0);
      expect(truth.pid).toBeGreaterThan(0);
      expect(truth.screenWidth).toBeGreaterThan(0);
      expect(truth.screenHeight).toBeGreaterThan(0);
      await use(truth);
    } finally {
      cleanupIsolatedE2eConfig();
      const hostAfter = snapshotHostConfig();
      expect(hostAfter).toEqual(hostBefore);
    }
  },
});

async function openReadyLauncher(
  app: { open: () => Promise<void> },
  desktop: { window: (w: { title: string }) => Promise<{ title: () => Promise<string> }> },
  screen: { getByTestId: (id: string) => any },
  truth: DeviceGroundTruth,
): Promise<void> {
  await app.open();
  const win = await desktop.window({ title: 'Android UI Inspector' });
  expect(await win.title()).toBe('Android UI Inspector');
  await expect(screen.getByTestId('launcher-dev-0')).toContainText(truth.serial, { timeout: 15_000 });
  await expect(screen.getByTestId('launcher-proc-0')).toContainText(truth.pkg, { timeout: 15_000 });
  await expect(screen.getByTestId('launcher-start-btn')).toContainText('开始调试', { timeout: 15_000 });
}

async function connectWorkspace(
  app: { open: () => Promise<void> },
  desktop: { window: (w: { title: string }) => Promise<{ title: () => Promise<string> }> },
  screen: { getByTestId: (id: string) => any },
  truth: DeviceGroundTruth,
): Promise<void> {
  await openReadyLauncher(app, desktop, screen, truth);
  await screen.getByTestId('launcher-start-btn').tap();
  await expect(screen.getByTestId('workspace-mode-badge')).toContainText('探针已挂载', {
    timeout: 20_000,
  });
  await expect(screen.getByTestId('phone-screen-stage')).toBeVisible({ timeout: 10_000 });
}

describe('Android UI Inspector desktop app', { platforms: ['macos'] }, () => {
  test('discovers online Android device and running debuggable app matching ADB ground truth', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange & Act
    await openReadyLauncher(app, desktop, screen, truth);

    // Assert
    const devBtn = screen.getByTestId('launcher-dev-0');
    await expect(devBtn).toContainText(truth.model);
    await expect(devBtn).toContainText(truth.serial);
    await expect(devBtn).toContainText(truth.abi);
    await expect(devBtn).toContainText(`API ${truth.apiLevel}`);

    const procBtn = screen.getByTestId('launcher-proc-0');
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

    // Assert: toolbar, phone canvas geometry, page badges, source/IDE actions, and right property card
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
    // Arrange: pause auto-sync on animated real apps so it cannot overwrite the hit-test status message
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

      // Act: click inside the rendered phone screenshot canvas to trigger hit-test selection
      await screen.tapAt({
        x: Math.round(box!.x + box!.width * 0.5),
        y: Math.round(box!.y + box!.height * 0.5),
      });

      // Assert: status bar reports canvas hit-test coordinates & node id, and property panel stays populated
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

  test('navigates hierarchy tree via keyboard arrows and copies node metadata to clipboard', async ({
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

    // Act 1: Navigate up in the hierarchy tree via ArrowUp keyboard shortcut
    await desktop.keyboard.press('ArrowUp');
    await classBtn.tap();

    // Assert 1: Copying class updates status bar confirmation
    await expect(statusBar).toContainText('已复制类名:', { timeout: 10_000 });

    // Act 2: Navigate down via ArrowDown and copy node bounds
    await desktop.keyboard.press('ArrowDown');
    await boundsBtn.tap();

    // Assert 2: Copying bounds updates status bar confirmation
    await expect(statusBar).toContainText('已复制尺寸坐标:', { timeout: 10_000 });
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
  });

  test('toggles bounds overlay, tree filter chips, auto-sync, manual refresh, and ADB log drawer', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await connectWorkspace(app, desktop, screen, truth);

    // Act & Assert 1: All-bounds overlay toggle (handles persisted initial state from config.json)
    const boundsBtn = screen.getByTestId('toggle-all-bounds');
    const initialBounds = (await boundsBtn.textContent()) ?? '';
    const toggledBounds = initialBounds.includes('开') ? '全部边框: 关' : '全部边框: 开';
    const restoredBounds = initialBounds.includes('开') ? '全部边框: 开' : '全部边框: 关';
    await boundsBtn.tap();
    await expect(boundsBtn).toContainText(toggledBounds);
    await boundsBtn.tap();
    await expect(boundsBtn).toContainText(restoredBounds);

    // Act & Assert 2: Hierarchy tree chips (compact system layers + visible only)
    await screen.getByTestId('toggle-compact-tree').tap();
    await screen.getByTestId('toggle-compact-tree').tap();
    await screen.getByTestId('toggle-hide-invisible').tap();
    await screen.getByTestId('toggle-hide-invisible').tap();

    // Act & Assert 3: Auto-sync toggle
    const autoSyncBtn = screen.getByTestId('btn-auto-sync');
    await expect(autoSyncBtn).toContainText('自动同步: 开');
    await autoSyncBtn.tap();
    await expect(autoSyncBtn).toContainText('自动同步: 关');
    await autoSyncBtn.tap();
    await expect(autoSyncBtn).toContainText('自动同步: 开');

    // Act & Assert 4: Manual snapshot refresh
    await screen.getByTestId('btn-refresh-snap').tap();
    await expect(screen.getByTestId('status-bar-text')).toContainText('个窗口快照', {
      timeout: 15_000,
    });

    // Act & Assert 5: ADB log drawer open via button and close via Esc shortcut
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
    await expect(screen.getByTestId('tree-match-count')).toContainText('项', { timeout: 10_000 });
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
    await expect(screen.getByTestId('tree-match-count')).toContainText('项', { timeout: 10_000 });
    await desktop.keyboard.press('Escape');
    await expect(screen.getByTestId('tree-match-count')).toBeHidden();
  });

  test('hot-edits a numeric View property live and restores via single-node reset and reset-all', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange: select a non-window-root child if a PopupDecorView/DecorView is auto-selected
    await connectWorkspace(app, desktop, screen, truth);
    const dirtyIndicator = screen.getByTestId('status-dirty-indicator');
    const selectedClass = (await screen.getByTestId('copy-node-class').textContent()) ?? '';
    if (selectedClass.includes('DecorView')) {
      await desktop.keyboard.press('ArrowDown');
    }
    const incWidth = screen.getByTestId('inc-width');
    await expect(dirtyIndicator).not.toContainText('存在内存热修改');
    await expect(incWidth).toBeVisible({ timeout: 10_000 });

    // Act & Assert 1: Hot-edit then restore via single-node reset button
    await incWidth.tap();
    await expect(dirtyIndicator).toContainText('存在内存热修改', { timeout: 10_000 });
    await screen.getByTestId('btn-reset-node').tap();
    await expect(dirtyIndicator).not.toContainText('存在内存热修改', { timeout: 10_000 });

    // Act & Assert 2: Hot-edit again then restore via toolbar reset-all button
    await incWidth.tap();
    await expect(dirtyIndicator).toContainText('存在内存热修改', { timeout: 10_000 });
    await screen.getByTestId('btn-reset-all').tap();
    await expect(dirtyIndicator).not.toContainText('存在内存热修改', { timeout: 10_000 });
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

    // Act & Assert 1: Toggle dp <-> px unit display regardless of persisted initial unit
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

    // Use bottom status bar as outside-click target (far from macOS titlebar/menu bar and all top popovers)
    const statusBarBox = await statusBar.boundingBox();
    expect(statusBarBox).not.toBeNull();
    const outsidePoint = {
      x: Math.round(statusBarBox!.x + statusBarBox!.width * 0.5),
      y: Math.round(statusBarBox!.y + statusBarBox!.height * 0.5),
    };

    // Act & Assert 1: Open IDE menu, verify placement below trigger and click-through occlusion over row 2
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

    // Act & Assert 2: Re-clicking an open trigger closes its popover without reopening
    await ideBtn.tap();
    await expect(idePopover).toBeVisible();
    await ideBtn.tap();
    await expect(idePopover).toBeHidden();

    // Act & Assert 3: Switching to another toolbar trigger closes previous popover in one click, and outside click dismisses
    await ideBtn.tap();
    await expect(idePopover).toBeVisible();
    await targetBtn.tap();
    await expect(idePopover).toBeHidden();
    await expect(procPopover).toBeVisible();
    await screen.tapAt(outsidePoint);
    await expect(procPopover).toBeHidden();

    // Act & Assert 4: Open source directory popover above workspace panels and dismiss via outside click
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

  test('stays fast and leak-free across repeated real-app refreshes and tree filtering', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    const readPssKb = (): number => {
      const out = runAdb(['-s', truth.serial, 'shell', 'dumpsys', 'meminfo', truth.pkg]);
      const match = out.match(/TOTAL\s+(\d+)/);
      return match ? Number.parseInt(match[1]!, 10) : 0;
    };

    // Arrange
    const pssBefore = readPssKb();
    await openReadyLauncher(app, desktop, screen, truth);
    const tConnect0 = Date.now();
    await screen.getByTestId('launcher-start-btn').tap();
    await expect(screen.getByTestId('workspace-mode-badge')).toContainText('探针已挂载', {
      timeout: 20_000,
    });
    await expect(screen.getByTestId('phone-screen-stage')).toBeVisible({ timeout: 10_000 });
    const connectMs = Date.now() - tConnect0;

    // Disable auto-sync before measuring manual refreshes so background animations cannot disable btn-refresh-snap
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

      // Act 2: Live tree search on the full real-app hierarchy
      const searchBox = screen.getByRole('textbox', '搜索 ID / 类名 / 文案 (⌘F)');
      const tFilter0 = Date.now();
      await searchBox.fill('TextView');
      await expect(screen.getByTestId('tree-match-count')).toContainText('项', { timeout: 10_000 });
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

    // Assert: latency bounds, live target PID, and no runaway target memory growth
    const pssAfter = readPssKb();
    console.log(
      `[Perf E2E] connect=${connectMs}ms, 5x refresh=[${refreshTimesMs.join(',')}]ms (median=${medianRefreshMs}ms), filter=${filterMs}ms, target PSS=${pssBefore}KB -> ${pssAfter}KB`,
    );
    expect(connectMs).toBeLessThan(8_000);
    expect(medianRefreshMs).toBeLessThan(2_500);
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
    expect(pssAfter - pssBefore).toBeLessThan(80_000);
  });
});
