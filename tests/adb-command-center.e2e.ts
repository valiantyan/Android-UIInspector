import { execFileSync } from 'node:child_process';
import { describe, test as base } from '@e2e-dev/desktop';
import { expect } from 'e2e';
import {
  cleanupIsolatedE2eConfig,
  resetIsolatedE2eConfig,
  snapshotHostConfig,
} from './isolated-config.ts';

interface DeviceTruth {
  readonly serial: string;
  readonly state: string;
}

function runAdb(args: readonly string[]): string {
  return execFileSync('adb', args, { encoding: 'utf8', timeout: 15_000 }).trim();
}

function readClipboard(): string {
  return execFileSync('pbpaste', [], { encoding: 'utf8', timeout: 5_000 });
}

function resolveOnlineDevice(): DeviceTruth {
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
  const state = runAdb(['-s', serial, 'get-state']);
  return { serial, state };
}

const test = base.extend<{ truth: DeviceTruth }>({
  truth: async ({}, use) => {
    const hostBefore = snapshotHostConfig();
    resetIsolatedE2eConfig();
    try {
      const truth = resolveOnlineDevice();
      expect(truth.serial.length).toBeGreaterThan(0);
      expect(truth.state).toBe('device');
      await use(truth);
    } finally {
      cleanupIsolatedE2eConfig();
      const hostAfter = snapshotHostConfig();
      expect(hostAfter).toEqual(hostBefore);
    }
  },
});

describe('ADB Command Center independent window', () => {
  test('opens from Launcher without attaching an app, executes host & device commands, and guards destructive actions', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    await app.open();
    const mainWin = await desktop.window({ title: 'Android UI Inspector' });
    expect(await mainWin.title()).toBe('Android UI Inspector');

    await expect(screen.getByTestId('launcher-dev-0')).toContainText(truth.serial, {
      timeout: 15_000,
    });

    // Open ADB Command Center directly from Launcher titlebar
    const adbWin = await desktop.waitForWindow(
      () => screen.getByTestId('launcher-open-adb-window').tap(),
      { timeout: 15_000 },
    );
    expect(await adbWin.title()).toContain('ADB 命令中心');
    await expect(screen.getByTestId('adb-win-device-picker')).toContainText(truth.serial, {
      timeout: 10_000,
    });

    // 0. Default book-style landing tab is "高频常用" with curated commands (not dumping all 66)
    await expect(screen.getByTestId('adb-catalog-page-header')).toContainText('高频常用', {
      timeout: 5_000,
    });
    await expect(screen.getByTestId('adb-cmd-devices')).toBeVisible({ timeout: 5_000 });
    await expect(screen.getByTestId('adb-cmd-install')).toBeVisible({ timeout: 5_000 });
    await expect(screen.getByTestId('adb-cmd-sideload')).not.toBeVisible();

    // 1. Run default Host command (`devices -l`) and verify exit 0 + real serial in output
    await screen.getByTestId('btn-adb-run-form').tap();
    await expect(screen.getByTestId('adb-console-status')).toContainText('exit 0', {
      timeout: 15_000,
    });
    await expect(screen.getByTestId('adb-tab-history')).toContainText('执行历史 (1)', {
      timeout: 10_000,
    });
    await screen.getByTestId('btn-adb-copy-output').tap();
    await expect
      .poll(() => readClipboard(), { timeout: 5_000 })
      .toContain(truth.serial);

    // 2. Flip to "常规与服务" chapter bookmark; verify destructive guard on `kill-server`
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
    await expect(screen.getByTestId('adb-tab-history')).toContainText('执行历史 (1)', {
      timeout: 5_000,
    });

    // 3. Run `adb help` (long output lines) and verify bidirectional scroll region + complete long URL preserved
    await screen.getByTestId('adb-cmd-help').tap();
    await expect(screen.getByTestId('adb-cmd-preview')).toContainText('adb help', {
      timeout: 5_000,
    });
    await screen.getByTestId('btn-adb-run-form').tap();
    await expect(screen.getByTestId('adb-tab-history')).toContainText('执行历史 (2)', {
      timeout: 15_000,
    });
    await expect(screen.getByTestId('adb-console-output-wrap')).toBeVisible({ timeout: 5_000 });
    await screen.getByTestId('btn-adb-copy-output').tap();
    await expect
      .poll(() => readClipboard(), { timeout: 5_000 })
      .toContain('docs/user/adb.1.md');

    // 4. Flip to "设备控制/安全" chapter bookmark, run device-scoped `get-state`, verify `-s <serial>` & real state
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
    await expect(screen.getByTestId('adb-tab-history')).toContainText('执行历史 (3)', {
      timeout: 15_000,
    });
    await expect(screen.getByTestId('adb-console-status')).toContainText('exit 0', {
      timeout: 10_000,
    });
    await screen.getByTestId('btn-adb-copy-output').tap();
    await expect
      .poll(() => readClipboard(), { timeout: 5_000 })
      .toContain(truth.state);

    // 5. Star built-in command `get_state`, verify it appears in "我的收藏" bookmark, then unstar to restore clean state
    await screen.getByTestId('adb-cmd-star-get_state').tap();
    await screen.getByTestId('adb-cat-fav').tap();
    await expect(screen.getByTestId('adb-catalog-page-header')).toContainText('我的收藏', {
      timeout: 5_000,
    });
    await expect(screen.getByTestId('adb-cmd-get_state')).toBeVisible({ timeout: 5_000 });
    await screen.getByTestId('adb-cmd-star-get_state').tap();
    await expect(screen.getByTestId('adb-cmd-get_state')).not.toBeVisible({ timeout: 5_000 });
  });
});
