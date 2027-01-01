import { type Desktop, describe, test as base } from '@e2e-dev/desktop';
import { type App, type Screen, expect } from 'e2e';
import {
  deviceButtonBySerial,
  readClipboard,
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

interface DeviceTruth {
  readonly serial: string;
  readonly state: string;
}

const test = base.extend<{ truth: DeviceTruth }>({
  truth: async ({}, use) => {
    const hostBefore = snapshotHostConfig();
    resetIsolatedE2eConfig();
    resetIsolatedE2eExportDir();
    try {
      const serial = resolveOnlineSerial();
      const state = runAdb(['-s', serial, 'get-state']);
      expect(serial.length).toBeGreaterThan(0);
      expect(state).toBe('device');
      await use({ serial, state });
    } finally {
      cleanupIsolatedE2eConfig();
      cleanupIsolatedE2eExportDir();
      const hostAfter = snapshotHostConfig();
      expect(hostAfter).toEqual(hostBefore);
    }
  },
});

async function openAdbCommandCenter(
  app: App,
  desktop: Desktop,
  screen: Screen,
  truth: DeviceTruth,
): Promise<void> {
  await app.open();
  const mainWin = await desktop.window({ title: 'Android UI Inspector' });
  expect(await mainWin.title()).toBe('Android UI Inspector');

  const devBtn = deviceButtonBySerial(screen, truth.serial);
  await expect(devBtn).toBeVisible({ timeout: 15_000 });
  await devBtn.tap();

  const adbWin = await desktop.waitForWindow(
    () => screen.getByTestId('launcher-open-adb-window').tap(),
    { timeout: 15_000 },
  );
  expect(await adbWin.title()).toContain('ADB 命令中心');
  await expect(screen.getByTestId('adb-win-device-picker')).toContainText(truth.serial, {
    timeout: 10_000,
  });
}

describe('ADB Command Center independent window', { platforms: ['macos'] }, () => {
  test('opens from Launcher with curated frequent chapter and executes host devices command', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await openAdbCommandCenter(app, desktop, screen, truth);

    // Assert default curated frequent tab (excludes deep system commands like sideload)
    await expect(screen.getByTestId('adb-catalog-page-header')).toContainText('高频常用', {
      timeout: 5_000,
    });
    await expect(screen.getByTestId('adb-cmd-devices')).toBeVisible({ timeout: 5_000 });
    await expect(screen.getByTestId('adb-cmd-install')).toBeVisible({ timeout: 5_000 });
    await expect(screen.getByTestId('adb-cmd-sideload')).not.toBeVisible();

    // Act: run default host command (`devices -l`)
    await screen.getByTestId('btn-adb-run-form').tap();

    // Assert: exit 0, history incremented, and real serial present in copied output
    await expect(screen.getByTestId('adb-console-status')).toContainText('exit 0', {
      timeout: 15_000,
    });
    await expect(screen.getByTestId('adb-tab-history')).toContainText('执行历史 (1)', {
      timeout: 10_000,
    });
    await screen.getByTestId('btn-adb-copy-output').tap();
    await expect.poll(() => readClipboard(), { timeout: 5_000 }).toContain(truth.serial);
  });

  test('guards destructive kill-server action and preserves long adb help output', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await openAdbCommandCenter(app, desktop, screen, truth);

    // Act & Assert 1: Destructive guard on `kill-server`
    await screen.getByTestId('adb-cat-0').tap();
    await expect(screen.getByTestId('adb-catalog-page-header')).toContainText('常规与服务', {
      timeout: 5_000,
    });
    await screen.getByTestId('adb-cmd-kill_server').tap();
    await expect(screen.getByTestId('adb-cmd-preview')).toContainText('adb kill-server', {
      timeout: 5_000,
    });
    await screen.getByTestId('btn-adb-run-form').tap();
    await expect(screen.getByTestId('adb-danger-confirm-banner')).toContainText('adb kill-server', {
      timeout: 5_000,
    });
    await screen.getByTestId('btn-adb-danger-cancel').tap();
    await expect(screen.getByTestId('adb-tab-history')).toContainText('执行历史 (0)', {
      timeout: 5_000,
    });

    // Act & Assert 2: `adb help` long output lines preserved intact in scroll region & clipboard
    await screen.getByTestId('adb-cmd-help').tap();
    await expect(screen.getByTestId('adb-cmd-preview')).toContainText('adb help', {
      timeout: 5_000,
    });
    await screen.getByTestId('btn-adb-run-form').tap();
    await expect(screen.getByTestId('adb-tab-history')).toContainText('执行历史 (1)', {
      timeout: 15_000,
    });
    await expect(screen.getByTestId('adb-console-output-wrap')).toBeVisible({ timeout: 5_000 });
    await screen.getByTestId('btn-adb-copy-output').tap();
    await expect.poll(() => readClipboard(), { timeout: 5_000 }).toContain('docs/user/adb.1.md');
  });

  test('executes device-scoped get-state with serial injection and toggles favorites', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await openAdbCommandCenter(app, desktop, screen, truth);

    // Act 1: Run device-scoped `get-state`
    await screen.getByTestId('adb-cat-7').tap();
    await expect(screen.getByTestId('adb-catalog-page-header')).toContainText('设备控制/安全', {
      timeout: 5_000,
    });
    await screen.getByTestId('adb-cmd-get_state').tap();
    await expect(screen.getByTestId('adb-cmd-preview')).toContainText(
      `adb -s ${truth.serial} get-state`,
      { timeout: 5_000 },
    );
    await screen.getByTestId('btn-adb-run-form').tap();

    // Assert 1: Output matches live `adb get-state`
    await expect(screen.getByTestId('adb-tab-history')).toContainText('执行历史 (1)', {
      timeout: 15_000,
    });
    await expect(screen.getByTestId('adb-console-status')).toContainText('exit 0', {
      timeout: 10_000,
    });
    await screen.getByTestId('btn-adb-copy-output').tap();
    await expect.poll(() => readClipboard(), { timeout: 5_000 }).toContain(truth.state);

    // Act & Assert 2: Star & unstar favorite
    await screen.getByTestId('adb-cmd-star-get_state').tap();
    await screen.getByTestId('adb-cat-fav').tap();
    await expect(screen.getByTestId('adb-catalog-page-header')).toContainText('我的收藏', {
      timeout: 5_000,
    });
    await expect(screen.getByTestId('adb-cmd-get_state')).toBeVisible({ timeout: 5_000 });
    await screen.getByTestId('adb-cmd-star-get_state').tap();
    await expect(screen.getByTestId('adb-cmd-get_state')).not.toBeVisible({ timeout: 5_000 });
  });

  test('aborts a running streaming ADB command cleanly via Stop button', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await openAdbCommandCenter(app, desktop, screen, truth);
    const rawInput = screen.getByRole(
      'textbox',
      '直接输入任意 adb 子命令与参数（如 shell dumpsys activity top）...',
    );
    await expect(rawInput).toBeVisible({ timeout: 10_000 });

    // Act 1: Launch a long-running streaming shell command that prints an immediate marker then sleeps
    await rawInput.fill('shell sh -c "echo AUI_STREAM_STARTED; sleep 30"');
    await screen.getByTestId('btn-adb-run-raw').tap();

    // Assert 1: Streaming run is active and Stop button appears
    await expect(screen.getByTestId('adb-console-status')).toContainText('运行中', {
      timeout: 10_000,
    });
    const stopBtn = screen.getByTestId('btn-adb-stop');
    await expect(stopBtn).toBeVisible({ timeout: 10_000 });

    // Act 2: Abort the streaming command via Stop button
    await stopBtn.tap();

    // Assert 2: Command aborts cleanly, Stop button disappears, status & history show `已中止`
    await expect(screen.getByTestId('adb-console-status')).toContainText('已中止', {
      timeout: 10_000,
    });
    await expect(stopBtn).toBeHidden({ timeout: 10_000 });
    await expect(screen.getByTestId('adb-tab-history')).toContainText('执行历史 (1)', {
      timeout: 10_000,
    });
    await screen.getByTestId('btn-adb-copy-output').tap();
    await expect.poll(() => readClipboard(), { timeout: 5_000 }).toContain('已手动中止');
  });

  test('renders multi-row push, install, and am_start forms completely unclipped without squeezing run controls', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await openAdbCommandCenter(app, desktop, screen, truth);

    // Act & Assert 1: `push` second row (`/sdcard/Download/`) and picker sit completely inside viewport
    await screen.getByTestId('adb-cmd-push').tap();
    const formViewport = screen.getByTestId('adb-form-params-viewport');
    const pushRemoteInput = screen.getByRole('textbox', '/sdcard/Download/');
    await expect(pushRemoteInput).toBeVisible({ timeout: 5_000 });
    await expect(formViewport).toBeVisible({ timeout: 5_000 });
    const pushViewportBox = await formViewport.boundingBox();
    const pushRemoteBox = await pushRemoteInput.boundingBox();
    expect(pushViewportBox).not.toBeNull();
    expect(pushRemoteBox).not.toBeNull();
    expect(pushViewportBox!.height).toBeGreaterThanOrEqual(88);
    expect(pushRemoteBox!.height).toBeGreaterThanOrEqual(22);
    expect(pushRemoteBox!.y + pushRemoteBox!.height).toBeLessThanOrEqual(
      pushViewportBox!.y + pushViewportBox!.height + 2,
    );

    // Act & Assert 2: `install` APK input & file picker unclipped; long path never squeezes Run button
    await screen.getByTestId('adb-cmd-install').tap();
    const apkInput = screen.getByRole('textbox', '选择或输入 .apk 路径');
    const apkPickBtn = screen.getByTestId('adb-pick-install-apk');
    await expect(apkInput).toBeVisible({ timeout: 5_000 });
    await expect(apkPickBtn).toBeVisible({ timeout: 5_000 });
    const installViewportBox = await formViewport.boundingBox();
    const apkBox = await apkInput.boundingBox();
    const pickBox = await apkPickBtn.boundingBox();
    expect(installViewportBox).not.toBeNull();
    expect(apkBox).not.toBeNull();
    expect(pickBox).not.toBeNull();
    expect(installViewportBox!.height).toBeGreaterThanOrEqual(88);
    expect(apkBox!.height).toBeGreaterThanOrEqual(22);
    expect(apkBox!.y + apkBox!.height).toBeLessThanOrEqual(
      installViewportBox!.y + installViewportBox!.height + 2,
    );
    expect(pickBox!.y + pickBox!.height).toBeLessThanOrEqual(
      installViewportBox!.y + installViewportBox!.height + 2,
    );

    await apkInput.fill(
      '/Users/demo/Desktop/very-long-test-build-name-Music_dev_1.16.7.0-1a8aa38-CAPTURE_261231.apk',
    );
    const previewBox = await screen.getByTestId('adb-cmd-preview').boundingBox();
    const runBox = await screen.getByTestId('btn-adb-run-form').boundingBox();
    expect(previewBox).not.toBeNull();
    expect(runBox).not.toBeNull();
    expect(runBox!.width).toBeGreaterThanOrEqual(68);
    expect(runBox!.x).toBeGreaterThanOrEqual(previewBox!.x + previewBox!.width - 4);

    // Act & Assert 3: 6-param `am_start` shows last input (`extra`) unclipped inside viewport
    await screen.getByTestId('adb-cmd-am_start').tap();
    const extraInput = screen.getByRole('textbox', '可选，如 --es key val');
    await expect(extraInput).toBeVisible({ timeout: 5_000 });
    const amViewportBox = await formViewport.boundingBox();
    const extraBox = await extraInput.boundingBox();
    expect(amViewportBox).not.toBeNull();
    expect(extraBox).not.toBeNull();
    expect(amViewportBox!.height).toBeGreaterThanOrEqual(135);
    expect(extraBox!.height).toBeGreaterThanOrEqual(22);
    expect(extraBox!.y + extraBox!.height).toBeLessThanOrEqual(
      amViewportBox!.y + amViewportBox!.height + 2,
    );
  });

  test('fixes install default flags, dumpsys service switching, am_start empty guard, shell_custom quotes, and reconnect offline', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    await openAdbCommandCenter(app, desktop, screen, truth);
    const preview = screen.getByTestId('adb-cmd-preview');

    // Act & Assert 1: `install` defaults omit `-g` while retaining `-r -t`
    await screen.getByTestId('adb-cmd-install').tap();
    const apkInput = screen.getByRole('textbox', '选择或输入 .apk 路径');
    await apkInput.fill('/tmp/vanso_demo.apk');
    await expect(preview).toContainText(
      `adb -s ${truth.serial} install -r -t /tmp/vanso_demo.apk`,
      { timeout: 5_000 },
    );
    await expect(preview).not.toContainText(' -g ');

    // Act & Assert 2: `am_start` blocks empty target parameters cleanly
    await screen.getByTestId('adb-cmd-am_start').tap();
    await expect(preview).toContainText('请至少填写 Action、URI Data、组件名或附加参数之一', {
      timeout: 5_000,
    });

    // Act & Assert 3: `dumpsys` has no stale `top` default; `-l` and `window` succeed on device
    await screen.getByTestId('adb-cmd-dumpsys').tap();
    await expect(preview).toContainText(`adb -s ${truth.serial} shell dumpsys activity`, {
      timeout: 5_000,
    });
    await expect(preview).not.toContainText(' top');

    await screen.getByTestId('adb-choice-dumpsys-service-8').tap();
    await expect(preview).toContainText(`adb -s ${truth.serial} shell dumpsys -l`, {
      timeout: 5_000,
    });
    await screen.getByTestId('btn-adb-run-form').tap();
    await expect(screen.getByTestId('adb-tab-history')).toContainText('执行历史 (1)', {
      timeout: 15_000,
    });
    await expect(screen.getByTestId('adb-console-status')).toContainText('exit 0', {
      timeout: 10_000,
    });
    await screen.getByTestId('btn-adb-copy-output').tap();
    await expect
      .poll(() => readClipboard(), { timeout: 5_000 })
      .toContain('Currently running services:');

    await screen.getByTestId('adb-choice-dumpsys-service-1').tap();
    await expect(preview).toContainText(`adb -s ${truth.serial} shell dumpsys window`, {
      timeout: 5_000,
    });
    await screen.getByTestId('btn-adb-run-form').tap();
    await expect(screen.getByTestId('adb-tab-history')).toContainText('执行历史 (2)', {
      timeout: 15_000,
    });
    await expect(screen.getByTestId('adb-console-status')).toContainText('exit 0', {
      timeout: 10_000,
    });
    await screen.getByTestId('btn-adb-copy-output').tap();
    await expect.poll(() => readClipboard(), { timeout: 5_000 }).toContain('WINDOW MANAGER');

    // Act & Assert 4: `shell_custom` preserves quotes & spaces intact on remote device shell
    await screen.getByTestId('adb-cat-6').tap();
    await screen.getByTestId('adb-cmd-shell_custom').tap();
    const shellInput = screen.getByRole('textbox', '例如 ls -la "/sdcard/Download"');
    await shellInput.fill('echo "AUI QUOTE TEST"');
    await screen.getByTestId('btn-adb-run-form').tap();
    await expect(screen.getByTestId('adb-tab-history')).toContainText('执行历史 (3)', {
      timeout: 15_000,
    });
    await expect(screen.getByTestId('adb-console-status')).toContainText('exit 0', {
      timeout: 10_000,
    });
    await screen.getByTestId('btn-adb-copy-output').tap();
    await expect.poll(() => readClipboard(), { timeout: 5_000 }).toContain('AUI QUOTE TEST');

    // Act & Assert 5: `reconnect offline` omits `-s <serial>`
    await screen.getByTestId('adb-cat-0').tap();
    await screen.getByTestId('adb-cmd-reconnect').tap();
    await screen.getByTestId('adb-choice-reconnect-mode-2').tap();
    await expect(preview).toContainText('adb reconnect offline', { timeout: 5_000 });
    await expect(preview).not.toContainText('-s');
  });
});
