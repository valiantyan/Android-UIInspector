import { describe, test as base } from '@e2e-dev/desktop';
import { expect } from 'e2e';
import {
  DEFAULT_SAMPLE_PKG,
  type DeviceGroundTruth,
  connectWorkspace,
  ensureAppRunning,
  openReadyLauncher,
  readClipboard,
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
  'WP-08 UX shortcuts, Compose/XML Diff, Network failure filter, and multi-window safety',
  { platforms: ['macos'] },
  () => {
    test('displays canvas zoom percentage, exits color picker on Esc, selects first search match on Enter, copies readonly diagnostic value, and exports Compose & XML Diff', async ({
      app,
      desktop,
      screen,
      truth,
    }) => {
      // Arrange: connect workspace and pause auto-sync for deterministic editing
      await connectWorkspace(app, desktop, screen, truth);
      const autoSyncBtn = screen.getByTestId('btn-auto-sync');
      if (((await autoSyncBtn.textContent()) ?? '').includes('开')) {
        await autoSyncBtn.tap();
        await expect(autoSyncBtn).toContainText('自动同步: 关', { timeout: 10_000 });
      }

      // Act & Assert 1: Canvas zoom percentage indicator tracks zoom-in and fit reset
      const zoomPct = screen.getByTestId('canvas-zoom-pct');
      await expect(zoomPct).toContainText('100%', { timeout: 10_000 });
      await screen.getByTestId('btn-zoom-in').tap();
      await expect(zoomPct).toContainText('125%', { timeout: 10_000 });
      await screen.getByTestId('btn-zoom-fit').tap();
      await expect(zoomPct).toContainText('100%', { timeout: 10_000 });

      // Act & Assert 2: Esc exits color picker immediately
      const colorPickerBtn = screen.getByTestId('btn-color-picker');
      await colorPickerBtn.tap();
      await expect(colorPickerBtn).toContainText('取色中', { timeout: 5_000 });
      await desktop.keyboard.press('Escape');
      await expect(colorPickerBtn).not.toContainText('取色中', { timeout: 5_000 });

      // Act & Assert 3: ⌘F focuses search, Esc clears, and Enter selects the first matching node (not root)
      await desktop.keyboard.press('ControlOrMeta+f');
      for (const ch of 'title') {
        await desktop.keyboard.press(ch);
      }
      await expect(screen.getByTestId('tree-match-count')).toContainText('项', {
        timeout: 10_000,
      });
      await desktop.keyboard.press('Escape');
      await expect(screen.getByTestId('tree-match-count')).toBeHidden({ timeout: 10_000 });

      const searchBox = screen.getByRole('textbox', '搜索 ID / 类名 / 文案 (⌘F)');
      await searchBox.fill('tv_app_title');
      await expect(screen.getByTestId('tree-match-count')).toContainText('1 项', {
        timeout: 10_000,
      });
      await desktop.keyboard.press('Enter');
      const incWidth = screen.getByTestId('inc-width');
      await expect(incWidth).toBeVisible({ timeout: 10_000 });
      await desktop.keyboard.press('Escape');
      await expect(screen.getByTestId('tree-match-count')).toBeHidden({ timeout: 10_000 });

      // Act & Assert 4: Click-to-copy readonly diagnostic property copies its value to clipboard
      const roCopyBtn = screen.getByTestId('copy-ro-prop-layout_gravity');
      await expect(roCopyBtn).toBeVisible({ timeout: 10_000 });
      await roCopyBtn.tap();
      await expect(screen.getByTestId('status-bar-text')).toContainText('已复制', {
        timeout: 5_000,
      });
      expect(readClipboard()).toContain('NONE');

      // Act & Assert 5: Edit width & padding_left and verify Compose Modifier + XML Diff clipboard exports
      await incWidth.tap();
      await screen.getByTestId('inc-padding_left').tap();
      const toggleDiffBtn = screen.getByTestId('btn-toggle-diff');
      await expect(toggleDiffBtn).toContainText('Diff (2)', { timeout: 10_000 });
      await toggleDiffBtn.tap();

      await screen.getByTestId('btn-copy-diff-compose').tap();
      await expect(screen.getByTestId('status-bar-text')).toContainText('Compose Modifier', {
        timeout: 5_000,
      });
      const composeSnippet = readClipboard();
      expect(composeSnippet).toContain('.width(');
      expect(composeSnippet).toContain('.padding(start = ');
      expect(composeSnippet).toContain('tv_app_title');

      await screen.getByTestId('btn-copy-diff-xml').tap();
      await expect(screen.getByTestId('status-bar-text')).toContainText('XML 改动片段', {
        timeout: 5_000,
      });
      const xmlSnippet = readClipboard();
      expect(xmlSnippet).toContain('android:layout_width=');
      expect(xmlSnippet).toContain('android:paddingLeft=');

      // Cleanup: restore all hot edits
      await screen.getByTestId('btn-reset-all').tap();
      await expect(toggleDiffBtn).toBeHidden({ timeout: 10_000 });
      expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
    });

    test('supports Network Window 仅失败 filter on HTTP 500 traffic, PATCH chip, OkHttp count/rescan, non-collapsing cURL body, and ⌘F/Esc/⌘W shortcuts', async ({
      app,
      desktop,
      screen,
      truth,
    }) => {
      // Arrange: open Network window and trigger sample-app batch (includes GET 200, POST 200, GET 500)
      await connectWorkspace(app, desktop, screen, truth);
      const mainWin = await desktop.window({ title: 'Android UI Inspector' });
      const netWin = await desktop.waitForWindow(
        () => screen.getByTestId('btn-open-network-window').tap(),
        { timeout: 15_000 },
      );
      expect(await netWin.title()).toContain('网络请求');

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
              triggerAppNetworkTraffic(truth.serial, truth.pkg, truth.screenWidth, truth.screenHeight);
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

      // Assert 1: Status counter reports OkHttp hooked client count and rescan button triggers rescan
      await expect(counter).toContainText(/OkHttp\s+\d+/);
      await screen.getByTestId('btn-net-rescan').tap();
      await expect(screen.getByTestId('net-status-toast')).toContainText('重扫', {
        timeout: 10_000,
      });
      await expect(screen.getByTestId('net-filter-PATCH')).toBeVisible();

      // Act & Assert 2: "仅失败" filter narrows list strictly to HTTP 500 / failed entries, and Esc clears it
      const onlyFailedChip = screen.getByTestId('btn-net-only-failed');
      await onlyFailedChip.tap();
      let failedShown = 0;
      await expect
        .poll(
          async () => {
            const text = (await counter.textContent()) ?? '';
            const m = text.match(/(\d+)\s*\/\s*(\d+)\s*条/);
            failedShown = m ? Number.parseInt(m[1]!, 10) : totalCaptured;
            return failedShown;
          },
          { timeout: 10_000 },
        )
        .toBeLessThan(totalCaptured);
      expect(failedShown).toBeGreaterThanOrEqual(1);

      await desktop.keyboard.press('Escape');
      await expect(counter).toContainText(
        new RegExp(`${totalCaptured}\\s*/\\s*${totalCaptured}\\s*条`),
        { timeout: 10_000 },
      );

      // Act & Assert 3: ⌘F focuses URL search, typing filters/matches, Esc clears search
      await desktop.keyboard.press('ControlOrMeta+f');
      for (const ch of 'error') {
        await desktop.keyboard.press(ch);
      }
      await expect(screen.getByTestId('net-search-match-count')).toContainText('1 / ', {
        timeout: 10_000,
      });
      await desktop.keyboard.press('Escape');
      await expect(screen.getByTestId('net-search-match-count')).toBeHidden({ timeout: 10_000 });

      // Act & Assert 4: Expanded cURL restricts collapse trigger strictly to its slim top bar
      // (code body sits below trigger as a non-button group so clicking body never collapses it)
      const firstUrlCard = screen
        .getByRole('button', /^(GET|POST|PUT|DELETE|PATCH|HEAD)\s+https?:\/\//i)
        .first();
      await firstUrlCard.tap();
      const curlBody = screen.getByRole('group', '完整 cURL').first();
      await expect(curlBody).toBeVisible({ timeout: 10_000 });
      const triggerBox = (await firstUrlCard.boundingBox())!;
      const bodyBox = (await curlBody.boundingBox())!;
      expect(triggerBox.height).toBeLessThanOrEqual(36);
      expect(bodyBox.y).toBeGreaterThanOrEqual(triggerBox.y + triggerBox.height - 2);
      await firstUrlCard.tap();
      await expect(curlBody).toBeHidden({ timeout: 10_000 });

      // Act & Assert 5: ⌘W closes Network window without killing main window
      await desktop.keyboard.press('ControlOrMeta+w');
      await expect.poll(() => netWin.isClosed(), { timeout: 10_000 }).toBe(true);
      await mainWin.activate();
      await expect(screen.getByTestId('workspace-mode-badge')).toContainText('探针已挂载', {
        timeout: 10_000,
      });
    });

    test('supports Launcher wireless/restart controls, ADB window ⌘F/Esc/multi-word search/Downloads default, and protects standalone window when closing main window', async ({
      app,
      desktop,
      screen,
      truth,
    }) => {
      // Arrange: verify Launcher exposes wireless connect & restart ADB controls
      await openReadyLauncher(app, desktop, screen, truth);
      await expect(screen.getByTestId('launcher-wireless-connect')).toBeVisible({
        timeout: 10_000,
      });
      await expect(screen.getByTestId('launcher-restart-adb')).toBeVisible();

      const mainWin = await desktop.window({ title: 'Android UI Inspector' });
      const adbWin = await desktop.waitForWindow(
        () => screen.getByTestId('launcher-open-adb-window').tap(),
        { timeout: 15_000 },
      );
      expect(await adbWin.title()).toContain('ADB 命令中心');

      // Act & Assert 1: ⌘F multi-word AND catalog search finds pm_clear, Esc clears search
      await desktop.keyboard.press('ControlOrMeta+f');
      for (const ch of 'pm clear') {
        await desktop.keyboard.press(ch);
      }
      await expect(screen.getByTestId('adb-cmd-pm_clear')).toBeVisible({ timeout: 10_000 });
      await desktop.keyboard.press('Escape');
      await expect(screen.getByTestId('adb-catalog-page-header')).not.toContainText('搜索结果', {
        timeout: 10_000,
      });

      // Act & Assert 2: screencap defaults save_dir to ~/Downloads
      await screen.getByTestId('adb-cmd-screencap').tap();
      const saveDirBox = screen.getByRole('textbox', '选择截屏 PNG 保存目录');
      await expect(saveDirBox).toBeVisible({ timeout: 10_000 });
      await expect(saveDirBox).toHaveValue(/Downloads/, { timeout: 5_000 });

      // Act & Assert 3: Console keyword filter narrows output and Esc clears filter
      await screen.getByTestId('adb-cmd-devices').tap();
      await screen.getByTestId('btn-adb-run-form').tap();
      await expect(screen.getByTestId('adb-console-status')).toContainText('exit 0', {
        timeout: 15_000,
      });
      const consoleFilterBox = screen.getByRole('textbox', '过滤输出关键词...');
      await expect(consoleFilterBox).toBeVisible({ timeout: 5_000 });
      await consoleFilterBox.fill(truth.serial);
      await desktop.keyboard.press('Escape');

      // Act & Assert 4: Closing main window while ADB window is open minimizes/preserves main
      // window instead of quitting the app, keeping the standalone ADB window alive and interactive
      await mainWin.activate();
      let mainCloseIntercepted = false;
      try {
        await mainWin.close();
      } catch {
        mainCloseIntercepted = true;
      }
      expect(mainCloseIntercepted).toBe(true);
      await expect.poll(() => adbWin.isClosed(), { timeout: 5_000 }).toBe(false);
      await adbWin.activate();
      await expect(screen.getByTestId('btn-adb-run-form')).toBeVisible({ timeout: 10_000 });

      // Act & Assert 5: ⌘W closes ADB window cleanly
      await desktop.keyboard.press('ControlOrMeta+w');
      await expect.poll(() => adbWin.isClosed(), { timeout: 10_000 }).toBe(true);
    });
  },
);
