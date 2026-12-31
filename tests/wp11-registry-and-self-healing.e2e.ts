import net from 'node:net';
import { describe, test as base } from '@e2e-dev/desktop';
import { expect } from 'e2e';
import {
  type DeviceGroundTruth,
  connectWorkspace,
  ensureAppRunning,
  openReadyLauncher,
  readClipboard,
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
        ensureAppRunning(truth.serial, truth.pkg);
      }
      cleanupIsolatedE2eConfig();
      cleanupIsolatedE2eExportDir();
      const hostAfter = snapshotHostConfig();
      expect(hostAfter).toEqual(hostBefore);
    }
  },
});

function adbWireCmd(cmd: string): Buffer {
  const payload = Buffer.from(cmd, 'utf8');
  const lenHex = payload.length.toString(16).padStart(4, '0');
  return Buffer.concat([Buffer.from(lenHex, 'ascii'), payload]);
}

/**
 * Triggers a genuine transient socket disconnect on the live target process without killing the
 * process: opens a brief direct Smart Socket to `localabstract:aui_<pid>`, completes one Ping/Pong
 * handshake so `AgentEntry` preemptively closes the desktop's active socket, then immediately
 * closes this preempting socket so `SessionSupervisor` can auto-heal cleanly.
 */
async function triggerLiveProbePreemptionDisconnect(serial: string, pid: number): Promise<void> {
  const port = Number.parseInt(process.env.ANDROID_ADB_SERVER_PORT || '5037', 10) || 5037;
  await new Promise<void>((resolve, reject) => {
    const sock = net.createConnection({ host: '127.0.0.1', port });
    let buf = Buffer.alloc(0);
    let stage: 'transport' | 'localabstract' | 'pong' = 'transport';

    const timer = setTimeout(() => {
      sock.destroy();
      reject(new Error(`Timed out preempting localabstract:aui_${pid} on ${serial}`));
    }, 5_000);

    const finish = (err?: Error) => {
      clearTimeout(timer);
      sock.destroy();
      if (err) reject(err);
      else resolve();
    };

    sock.on('error', (err) => finish(err));
    sock.on('connect', () => {
      sock.write(adbWireCmd(`host:transport:${serial}`));
    });
    sock.on('data', (chunk) => {
      const bin = typeof chunk === 'string' ? Buffer.from(chunk, 'binary') : chunk;
      buf = Buffer.concat([buf, bin]);
      if (stage === 'transport' && buf.length >= 4) {
        const status = buf.subarray(0, 4).toString('ascii');
        buf = buf.subarray(4);
        if (status !== 'OKAY') {
          finish(new Error(`ADB transport failed: ${status}`));
          return;
        }
        stage = 'localabstract';
        sock.write(adbWireCmd(`localabstract:aui_${pid}`));
      }
      if (stage === 'localabstract' && buf.length >= 4) {
        const status = buf.subarray(0, 4).toString('ascii');
        buf = buf.subarray(4);
        if (status !== 'OKAY') {
          finish(new Error(`ADB localabstract:aui_${pid} failed: ${status}`));
          return;
        }
        stage = 'pong';
        // Frame format: [kind=1 (FRAME_JSON)][len: u32_be][json payload]
        const pingBody = Buffer.from(JSON.stringify({ type: 'Ping' }), 'utf8');
        const frameHdr = Buffer.alloc(5);
        frameHdr.writeUInt8(1, 0);
        frameHdr.writeUInt32BE(pingBody.length, 1);
        sock.write(Buffer.concat([frameHdr, pingBody]));
      }
      if (stage === 'pong' && buf.length >= 5) {
        const frameLen = buf.readUInt32BE(1);
        if (buf.length >= 5 + frameLen) {
          finish();
        }
      }
    });
  });
}

describe('WP-11 DeviceRegistry, Smart Socket command runner, and SessionSupervisor self-healing', { platforms: ['macos'] }, () => {
  test('auto-heals workspace session and refreshes snapshot after unexpected live-process disconnect', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange: connect Workspace to live debuggable sample-app
    await connectWorkspace(app, desktop, screen, truth);
    await expect(screen.getByTestId('workspace-mode-badge')).toContainText('探针已挂载', {
      timeout: 10_000,
    });
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);

    // Act: force a real socket disconnect while target PID remains alive (NO manual button click!)
    await triggerLiveProbePreemptionDisconnect(truth.serial, truth.pid);

    // Assert 1: SessionSupervisor automatically recovers within backoff budget and announces self-heal
    await expect(screen.getByTestId('status-bar-text')).toContainText('会话已自动自愈恢复', {
      timeout: 10_000,
    });
    await expect(screen.getByTestId('workspace-mode-badge')).toContainText('探针已挂载', {
      timeout: 10_000,
    });
    await expect(screen.getByTestId('phone-screen-stage')).toBeVisible({ timeout: 10_000 });

    // Assert 2: Healed session is genuinely live and serves fresh snapshots on the exact same PID
    await screen.getByTestId('btn-refresh-snap').tap();
    await expect(screen.getByTestId('status-bar-text')).toContainText('个窗口快照', {
      timeout: 15_000,
    });
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
  });

  test('executes ADB Command Center Smart Socket shell command and preserves launcher registry metadata', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange: single merged startup pipeline populates DeviceRegistry metadata on Launcher
    const { devBtn, procBtn } = await openReadyLauncher(app, desktop, screen, truth);
    await expect(devBtn).toContainText(truth.model);
    await expect(devBtn).toContainText(truth.abi);
    await expect(devBtn).toContainText(`API ${truth.apiLevel}`);
    await expect(procBtn).toContainText(`PID ${truth.pid}`);

    // Act: run a device-scoped shell command via ADB Command Center (direct Smart Socket shell,v2,raw:)
    const adbWin = await desktop.waitForWindow(
      () => screen.getByTestId('launcher-open-adb-window').tap(),
      { timeout: 15_000 },
    );
    expect(await adbWin.title()).toContain('ADB 命令中心');
    const rawInput = screen.getByRole(
      'textbox',
      '直接输入任意 adb 子命令与参数（如 shell dumpsys activity top）...',
    );
    await expect(rawInput).toBeVisible({ timeout: 10_000 });
    await rawInput.fill('shell getprop ro.product.model');
    await screen.getByTestId('btn-adb-run-raw').tap();

    // Assert: exit 0 and stdout matches live device model
    await expect(screen.getByTestId('adb-console-status')).toContainText('exit 0', {
      timeout: 15_000,
    });
    await screen.getByTestId('btn-adb-copy-output').tap();
    await expect.poll(() => readClipboard(), { timeout: 5_000 }).toContain(truth.model);
  });
});
