import { execFileSync } from 'node:child_process';
import type { Desktop } from '@e2e-dev/desktop';
import { expect, type App, type Locator, type Screen } from 'e2e';

export const DEFAULT_SAMPLE_PKG = 'com.example.inspectordemo';
export const DEFAULT_SAMPLE_RELEASE_PKG = 'com.example.inspectordemo.release';
export const SAMPLE_MAIN_ACTIVITY = 'com.example.inspectordemo.MainActivity';

export interface DeviceGroundTruth {
  readonly serial: string;
  readonly model: string;
  readonly abi: string;
  readonly apiLevel: string;
  readonly state: string;
  readonly pkg: string;
  readonly pid: number;
  readonly screenWidth: number;
  readonly screenHeight: number;
}

export interface HostMemorySample {
  readonly pid: number;
  readonly footprintMb: number;
  readonly rssMb: number;
  readonly rssKb: number;
}

export function runAdb(args: readonly string[]): string {
  return execFileSync('adb', args, { encoding: 'utf8', timeout: 15_000 }).trim();
}

export function readClipboard(): string {
  return execFileSync('pbpaste', [], { encoding: 'utf8', timeout: 5_000 });
}

export function escapeRegExp(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

export function readPid(serial: string, pkg: string): number | null {
  try {
    const out = runAdb(['-s', serial, 'shell', 'pidof', pkg]);
    const pid = Number.parseInt(out.split(/\s+/)[0] ?? '', 10);
    return Number.isFinite(pid) && pid > 0 ? pid : null;
  } catch {
    return null;
  }
}

export function hasAgentSocket(serial: string, pid: number): boolean {
  return runAdb(['-s', serial, 'shell', 'cat', '/proc/net/unix']).includes(`@aui_${pid}`);
}

export function parseDisplaySize(serial: string): { width: number; height: number } {
  const out = runAdb(['-s', serial, 'shell', 'wm', 'size']);
  const match =
    out.match(/Override size:\s*(\d+)x(\d+)/) ?? out.match(/Physical size:\s*(\d+)x(\d+)/);
  if (!match) {
    throw new Error(`Unable to parse display size from adb wm size: ${out}`);
  }
  return {
    width: Number.parseInt(match[1]!, 10),
    height: Number.parseInt(match[2]!, 10),
  };
}

/**
 * Strictly parses target process TOTAL PSS (KB) from `dumpsys meminfo`.
 * Throws immediately on parse failure so memory leak assertions can never pass on a silent 0.
 */
export function readTargetPssKb(serial: string, pkg: string): number {
  const out = runAdb(['-s', serial, 'shell', 'dumpsys', 'meminfo', pkg]);
  const match = out.match(/TOTAL PSS:\s*(\d+)/) ?? out.match(/^\s*TOTAL\s+(\d+)/m);
  if (!match) {
    throw new Error(`Unable to parse TOTAL PSS from dumpsys meminfo for ${pkg}:\n${out.slice(0, 400)}`);
  }
  const kb = Number.parseInt(match[1]!, 10);
  if (!Number.isFinite(kb) || kb <= 0) {
    throw new Error(`Parsed non-positive TOTAL PSS (${match[1]}) for ${pkg}`);
  }
  return kb;
}

export function sampleHostRssKb(): { pid: number; rssKb: number } {
  const pidRaw = execFileSync(
    'pgrep',
    ['-n', '-f', 'target/e2e/AndroidUIInspector.app/Contents/MacOS/inspector-app'],
    { encoding: 'utf8', timeout: 5_000 },
  ).trim();
  const pid = Number.parseInt(pidRaw, 10);
  if (!Number.isFinite(pid) || pid <= 0) {
    throw new Error(`Unable to locate running inspector-app PID: ${pidRaw}`);
  }

  const rssKbRaw = execFileSync('ps', ['-o', 'rss=', '-p', String(pid)], {
    encoding: 'utf8',
    timeout: 5_000,
  }).trim();
  const rssKb = Number.parseInt(rssKbRaw, 10);
  if (!Number.isFinite(rssKb) || rssKb <= 0) {
    throw new Error(`Unable to read host RSS for PID ${pid}: ${rssKbRaw}`);
  }
  return { pid, rssKb };
}

export function sampleHostMemory(): HostMemorySample {
  const { pid, rssKb } = sampleHostRssKb();
  const fpOut = execFileSync('footprint', ['-p', String(pid)], {
    encoding: 'utf8',
    timeout: 10_000,
  });
  const fpMatch = fpOut.match(/Footprint:\s*([\d.]+)\s*(B|KB|MB|GB)/i);
  if (!fpMatch) {
    throw new Error(`Unable to parse footprint output for PID ${pid}`);
  }
  const value = Number.parseFloat(fpMatch[1]!);
  const unit = fpMatch[2]!.toUpperCase();
  const footprintMb =
    unit === 'GB'
      ? value * 1024
      : unit === 'MB'
        ? value
        : unit === 'KB'
          ? value / 1024
          : value / (1024 * 1024);

  return {
    pid,
    footprintMb: Number(footprintMb.toFixed(1)),
    rssMb: Number((rssKb / 1024).toFixed(1)),
    rssKb,
  };
}

export function resolveOnlineSerial(): string {
  const preferred = process.env.ANDROID_SERIAL?.trim();
  const devicesOut = runAdb(['devices', '-l']);
  const onlineSerials = devicesOut
    .split('\n')
    .slice(1)
    .map((line) => line.trim())
    .filter((line) => line.length > 0 && /\sdevice(\s|$)/.test(line))
    .map((line) => line.split(/\s+/)[0]!);

  if (onlineSerials.length === 0) {
    throw new Error(`No online ADB device connected:\n${devicesOut}`);
  }
  if (preferred) {
    if (!onlineSerials.includes(preferred)) {
      throw new Error(`Requested ANDROID_SERIAL=${preferred} not found in online devices: ${onlineSerials.join(', ')}`);
    }
    return preferred;
  }
  return onlineSerials[0]!;
}

function isPackageInstalled(serial: string, pkg: string): boolean {
  try {
    const out = runAdb(['-s', serial, 'shell', 'pm', 'path', pkg]);
    return out.includes('package:');
  } catch {
    return false;
  }
}

export function ensureSampleApksInstalled(serial: string): void {
  if (
    isPackageInstalled(serial, DEFAULT_SAMPLE_PKG) &&
    isPackageInstalled(serial, DEFAULT_SAMPLE_RELEASE_PKG)
  ) {
    return;
  }
  execFileSync('./scripts/build-sample-app.sh', ['--if-needed', '--install', '--serial', serial], {
    encoding: 'utf8',
    timeout: 60_000,
  });
}

function isAppForeground(serial: string, pkg: string): boolean {
  try {
    const out = runAdb(['-s', serial, 'shell', 'dumpsys', 'window', 'displays']);
    return out
      .split('\n')
      .some((line) => line.includes('mCurrentFocus=') && line.includes(`${pkg}/`));
  } catch {
    return false;
  }
}

function resolveLauncherActivity(serial: string, pkg: string): string | null {
  if (pkg === DEFAULT_SAMPLE_PKG || pkg === DEFAULT_SAMPLE_RELEASE_PKG) {
    return `${pkg}/${SAMPLE_MAIN_ACTIVITY}`;
  }
  try {
    const out = runAdb(['-s', serial, 'shell', 'cmd', 'package', 'resolve-activity', '--brief', pkg]);
    const component = out
      .split('\n')
      .map((line) => line.trim())
      .find((line) => line.startsWith(`${pkg}/`));
    return component ?? null;
  } catch {
    return null;
  }
}

export function ensureAppRunning(serial: string, pkg: string): number {
  if (pkg === DEFAULT_SAMPLE_PKG || pkg === DEFAULT_SAMPLE_RELEASE_PKG) {
    ensureSampleApksInstalled(serial);
  }
  let pid = readPid(serial, pkg);
  if (pid !== null && isAppForeground(serial, pkg)) {
    return pid;
  }
  const component = resolveLauncherActivity(serial, pkg);
  if (component) {
    runAdb(['-s', serial, 'shell', 'am', 'start', '-W', '-n', component]);
  } else {
    runAdb([
      '-s',
      serial,
      'shell',
      'monkey',
      '-p',
      pkg,
      '-c',
      'android.intent.category.LAUNCHER',
      '1',
    ]);
  }
  const deadline = Date.now() + 15_000;
  while (Date.now() < deadline) {
    pid = readPid(serial, pkg);
    if (pid !== null && isAppForeground(serial, pkg)) {
      return pid;
    }
  }
  throw new Error(`Target app ${pkg} failed to launch/foreground on ${serial}`);
}

export function triggerAppNetworkTraffic(
  serial: string,
  pkg: string,
  screenWidth: number,
  screenHeight: number,
): void {
  if (pkg === DEFAULT_SAMPLE_PKG) {
    runAdb([
      '-s',
      serial,
      'shell',
      'am',
      'start',
      '-n',
      `${DEFAULT_SAMPLE_PKG}/${SAMPLE_MAIN_ACTIVITY}`,
      '--ez',
      'fire_network',
      'true',
    ]);
    return;
  }
  // Dynamic pull-to-refresh gesture derived strictly from live `wm size` dimensions
  const x = Math.round(screenWidth * 0.5);
  const yStart = Math.round(screenHeight * 0.3);
  const yEnd = Math.round(screenHeight * 0.78);
  runAdb([
    '-s',
    serial,
    'shell',
    'input',
    'swipe',
    String(x),
    String(yStart),
    String(x),
    String(yEnd),
    '300',
  ]);
}

export function resolveDeviceGroundTruth(pkgOverride?: string): DeviceGroundTruth {
  const serial = resolveOnlineSerial();
  const state = runAdb(['-s', serial, 'get-state']);
  const model = runAdb(['-s', serial, 'shell', 'getprop', 'ro.product.model']).replace(/_/g, ' ');
  const abi = runAdb(['-s', serial, 'shell', 'getprop', 'ro.product.cpu.abi']);
  const apiLevel = runAdb(['-s', serial, 'shell', 'getprop', 'ro.build.version.sdk']);
  const pkg = pkgOverride?.trim() || process.env.AUI_E2E_PKG?.trim() || DEFAULT_SAMPLE_PKG;
  const { width, height } = parseDisplaySize(serial);
  const pid = ensureAppRunning(serial, pkg);

  return {
    serial,
    model,
    abi,
    apiLevel,
    state,
    pkg,
    pid,
    screenWidth: width,
    screenHeight: height,
  };
}

export function deviceButtonBySerial(screen: Screen, serial: string): Locator {
  return screen.getByRole('button', new RegExp(escapeRegExp(serial))).first();
}

export function processButtonByPkg(screen: Screen, pkg: string): Locator {
  return screen.getByRole('button', new RegExp(`^${escapeRegExp(pkg)}\\b`)).first();
}

export async function openReadyLauncher(
  app: App,
  desktop: Desktop,
  screen: Screen,
  truth: DeviceGroundTruth,
): Promise<{ devBtn: Locator; procBtn: Locator }> {
  await app.open();
  const win = await desktop.window({ title: 'Android UI Inspector' });
  expect(await win.title()).toBe('Android UI Inspector');

  const devBtn = deviceButtonBySerial(screen, truth.serial);
  await expect(devBtn).toBeVisible({ timeout: 15_000 });
  await devBtn.tap();

  const procBtn = processButtonByPkg(screen, truth.pkg);
  await expect(procBtn).toBeVisible({ timeout: 15_000 });
  await procBtn.tap();

  await expect(screen.getByTestId('launcher-start-btn')).toContainText('开始调试', {
    timeout: 15_000,
  });
  return { devBtn, procBtn };
}

export async function connectWorkspace(
  app: App,
  desktop: Desktop,
  screen: Screen,
  truth: DeviceGroundTruth,
): Promise<void> {
  await openReadyLauncher(app, desktop, screen, truth);
  await screen.getByTestId('launcher-start-btn').tap();
  await expect(screen.getByTestId('workspace-mode-badge')).toContainText('探针已挂载', {
    timeout: 20_000,
  });
  await expect(screen.getByTestId('phone-screen-stage')).toBeVisible({ timeout: 10_000 });
}

export function parsePixelWidthFromBounds(boundsText: string): number {
  const m = boundsText.match(/\((\d+)×(\d+)\s*px\)/) ?? boundsText.match(/(\d+)×(\d+)\s*px/);
  if (!m) {
    throw new Error(`Unable to parse pixel width from bounds label: '${boundsText}'`);
  }
  return Number.parseInt(m[1]!, 10);
}
