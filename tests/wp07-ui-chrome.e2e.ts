import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync } from 'node:fs';
import path from 'node:path';
import { describe, test as base } from '@e2e-dev/desktop';
import { expect } from 'e2e';
import {
  DEFAULT_SAMPLE_PKG,
  DEFAULT_SAMPLE_RELEASE_PKG,
  type DeviceGroundTruth,
  connectWorkspace,
  deviceButtonBySerial,
  ensureAppRunning,
  openReadyLauncher,
  processButtonByPkg,
  resolveDeviceGroundTruth,
  runAdb,
  sampleHostRssKb,
  triggerAppNetworkTraffic,
} from './e2e-helpers.ts';
import {
  cleanupIsolatedE2eConfig,
  cleanupIsolatedE2eExportDir,
  resetIsolatedE2eConfig,
  resetIsolatedE2eExportDir,
  snapshotHostConfig,
} from './isolated-config.ts';

const EVIDENCE_DIR = path.resolve(
  'docs/tasks/0007-wp07-liquid-glass-a11y-and-chrome/evidence',
);

function saveEvidenceScreenshot(srcPath: string, filename: string): void {
  mkdirSync(EVIDENCE_DIR, { recursive: true });
  copyFileSync(srcPath, path.join(EVIDENCE_DIR, filename));
}

function resizeAppWindowByPid(
  pid: number,
  titleContains: string,
  width: number,
  height: number,
): { width: number; height: number } {
  // Use macOS ApplicationServices AXUIElementCreateApplication(pid) directly rather than
  // AppleScript System Events (which resolves `application process` by name and collides if
  // another installed copy of Android UI Inspector is open on the host).
  const pyScript = `
import ctypes, json, sys
pid = int(sys.argv[1])
title_sub = sys.argv[2]
w_req, h_req = float(sys.argv[3]), float(sys.argv[4])

ax = ctypes.CDLL("/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices")
cf = ctypes.CDLL("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")

class CGSize(ctypes.Structure):
    _fields_ = [("width", ctypes.c_double), ("height", ctypes.c_double)]

ax.AXUIElementCreateApplication.argtypes = [ctypes.c_int32]
ax.AXUIElementCreateApplication.restype = ctypes.c_void_p
ax.AXUIElementCopyAttributeValue.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.POINTER(ctypes.c_void_p)]
ax.AXUIElementCopyAttributeValue.restype = ctypes.c_int32
ax.AXUIElementSetAttributeValue.argtypes = [ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p]
ax.AXUIElementSetAttributeValue.restype = ctypes.c_int32
ax.AXValueCreate.argtypes = [ctypes.c_int32, ctypes.c_void_p]
ax.AXValueCreate.restype = ctypes.c_void_p
ax.AXValueGetValue.argtypes = [ctypes.c_void_p, ctypes.c_int32, ctypes.c_void_p]
ax.AXValueGetValue.restype = ctypes.c_bool

cf.CFStringCreateWithCString.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_uint32]
cf.CFStringCreateWithCString.restype = ctypes.c_void_p
cf.CFStringGetCString.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_long, ctypes.c_uint32]
cf.CFStringGetCString.restype = ctypes.c_bool
cf.CFArrayGetCount.argtypes = [ctypes.c_void_p]
cf.CFArrayGetCount.restype = ctypes.c_long
cf.CFArrayGetValueAtIndex.argtypes = [ctypes.c_void_p, ctypes.c_long]
cf.CFArrayGetValueAtIndex.restype = ctypes.c_void_p

kUTF8 = 0x08000100
kCGSize = 2
def cfstr(s): return cf.CFStringCreateWithCString(None, s.encode("utf-8"), kUTF8)
def read_str(ref):
    buf = ctypes.create_string_buffer(1024)
    return buf.value.decode("utf-8", errors="replace") if ref and cf.CFStringGetCString(ref, buf, 1024, kUTF8) else ""

app_el = ax.AXUIElementCreateApplication(pid)
wins = ctypes.c_void_p()
err = ax.AXUIElementCopyAttributeValue(app_el, cfstr("AXWindows"), ctypes.byref(wins))
if err != 0 or not wins.value:
    sys.exit(f"AXWindows failed for pid={pid} err={err}")

target_win = None
titles = []
for i in range(cf.CFArrayGetCount(wins)):
    win = cf.CFArrayGetValueAtIndex(wins, i)
    t_ref = ctypes.c_void_p()
    ax.AXUIElementCopyAttributeValue(win, cfstr("AXTitle"), ctypes.byref(t_ref))
    title = read_str(t_ref)
    titles.append(title)
    if title_sub in title:
        target_win = win
        break

if target_win is None:
    sys.exit(f"Window matching {title_sub!r} not found in pid={pid} titles={titles!r}")

req = CGSize(w_req, h_req)
ax_val = ax.AXValueCreate(kCGSize, ctypes.byref(req))
set_err = ax.AXUIElementSetAttributeValue(target_win, cfstr("AXSize"), ax_val)
if set_err != 0:
    sys.exit(f"AXUIElementSetAttributeValue(AXSize) failed err={set_err}")

sz_ref = ctypes.c_void_p()
ax.AXUIElementCopyAttributeValue(target_win, cfstr("AXSize"), ctypes.byref(sz_ref))
sz = CGSize()
ax.AXValueGetValue(sz_ref, kCGSize, ctypes.byref(sz))
print(json.dumps({"width": int(round(sz.width)), "height": int(round(sz.height))}))
`;
  const out = execFileSync(
    'python3',
    ['-c', pyScript, String(pid), titleContains, String(width), String(height)],
    { encoding: 'utf8', timeout: 8_000 },
  ).trim();
  const parsed = JSON.parse(out) as { width: number; height: number };
  return parsed;
}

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
          runAdb(['-s', truth.serial, 'shell', 'am', 'force-stop', DEFAULT_SAMPLE_RELEASE_PKG]);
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

describe('WP-07 Liquid Glass WCAG AA, slim toolbar, responsive layout, and unified chrome', { platforms: ['macos'] }, () => {
  test('maintains single-row 44px workspace toolbar, secondary IDE strip, dirty-only reset-all, and narrow spacing grid at 960x640', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange: connect workspace and resize main window to minimum 960x640
    await connectWorkspace(app, desktop, screen, truth);
    const { pid } = sampleHostRssKb();
    const winRect = resizeAppWindowByPid(pid, 'Android UI Inspector', 960, 640);
    expect(winRect.width).toBe(960);
    expect(winRect.height).toBe(640);

    // Wait for GPUI to settle layout at 960px width (theme button aligns near right edge <= 960)
    await expect
      .poll(
        async () => {
          const b = await screen.getByTestId('btn-toggle-theme').boundingBox();
          return b ? b.x + b.width : 9999;
        },
        { timeout: 5_000 },
      )
      .toBeLessThanOrEqual(962);

    // Pause auto-sync for deterministic layout measurements
    const autoSyncBtn = screen.getByTestId('btn-auto-sync');
    if (((await autoSyncBtn.textContent()) ?? '').includes('开')) {
      await autoSyncBtn.tap();
      await expect(autoSyncBtn).toContainText('自动同步: 关');
    }

    // Assert 1: Target capsule uses Role::Button and primary toolbar stays strictly single-row
    const backBtn = screen.getByTestId('btn-back-launcher');
    const targetBtn = screen.getByRole('button', new RegExp(truth.pkg.replace(/\./g, '\\.'))).first();
    const adbBtn = screen.getByTestId('btn-open-adb-window');
    const netBtn = screen.getByTestId('btn-open-network-window');
    const refreshBtn = screen.getByTestId('btn-refresh-snap');
    const themeBtn = screen.getByTestId('btn-toggle-theme');

    await expect(backBtn).toBeVisible();
    await expect(targetBtn).toBeVisible();
    await expect(adbBtn).toBeVisible();
    await expect(netBtn).toBeVisible();
    await expect(refreshBtn).toBeVisible();
    await expect(themeBtn).toBeVisible();

    const backBox = (await backBtn.boundingBox())!;
    const targetBox = (await targetBtn.boundingBox())!;
    const adbBox = (await adbBtn.boundingBox())!;
    const netBox = (await netBtn.boundingBox())!;
    const refreshBox = (await refreshBtn.boundingBox())!;
    const autoBox = (await autoSyncBtn.boundingBox())!;
    const themeBox = (await themeBtn.boundingBox())!;

    for (const box of [targetBox, adbBox, netBox, refreshBox, autoBox, themeBox]) {
      expect(Math.abs(box.y - backBox.y)).toBeLessThanOrEqual(6);
      expect(box.x + box.width).toBeLessThanOrEqual(960 + 2);
    }
    expect(targetBox.x).toBeGreaterThanOrEqual(backBox.x + backBox.width - 1);
    expect(adbBox.x).toBeGreaterThanOrEqual(targetBox.x + targetBox.width - 1);

    // Assert 2: btn-reset-all is hidden when clean; IDE & source sit on secondary page strip
    await expect(screen.getByTestId('btn-reset-all')).toBeHidden();
    const modeBadge = screen.getByTestId('workspace-mode-badge');
    const sourceBtn = screen.getByTestId('btn-workspace-source-root');
    const ideBtn = screen.getByTestId('btn-ide');
    await expect(modeBadge).toContainText('探针已挂载');
    await expect(sourceBtn).toBeVisible();
    await expect(ideBtn).toBeVisible();

    const sourceBox = (await sourceBtn.boundingBox())!;
    const ideBox = (await ideBtn.boundingBox())!;
    expect(ideBox.y).toBeGreaterThan(backBox.y + backBox.height);
    expect(Math.abs(ideBox.y - sourceBox.y)).toBeLessThanOrEqual(8);
    expect(ideBox.x).toBeGreaterThanOrEqual(sourceBox.x + sourceBox.width - 1);
    expect(ideBox.x + ideBox.width).toBeLessThanOrEqual(960 + 2);

    // Assert 3: Select editable view, verify `inc-width` fits in narrow 280px right panel at 960x640,
    // and verify dirty hot-edit reveals `btn-reset-all` on the SAME single top-bar row
    const searchBox = screen.getByRole('textbox', '搜索 ID / 类名 / 文案 (⌘F)');
    await searchBox.fill('tv_app_title');
    await expect(screen.getByTestId('tree-match-count')).toContainText('1 项', { timeout: 10_000 });
    await screen.getByRole('treeitem', /tv_app_title/).first().tap();
    await screen.getByTestId('btn-clear-tree-search').tap();

    const incWidth = screen.getByTestId('inc-width');
    await expect(incWidth).toBeVisible({ timeout: 10_000 });
    const incWidthBox = (await incWidth.boundingBox())!;
    expect(incWidthBox.x + incWidthBox.width).toBeLessThanOrEqual(960 + 2);

    // Dirty hot-edit reveals btn-reset-all on the SAME single top-bar row, then reset hides it again
    await incWidth.tap();
    const resetAllBtn = screen.getByTestId('btn-reset-all');
    await expect(resetAllBtn).toBeVisible({ timeout: 10_000 });
    const resetBox = (await resetAllBtn.boundingBox())!;
    expect(Math.abs(resetBox.y - backBox.y)).toBeLessThanOrEqual(6);
    expect(resetBox.x + resetBox.width).toBeLessThanOrEqual(960 + 2);
    await resetAllBtn.tap();
    await expect(resetAllBtn).toBeHidden({ timeout: 10_000 });

    // Assert 4: Verify narrow Spacing Grid 2-column geometry (zero horizontal overflow & zero column collision at 960px)
    // Row 0: padding_left (col 0) + padding_top (col 1); Row 1: padding_right (col 0) + padding_bottom (col 1)
    const decPadLeftBox = (await screen.getByTestId('dec-padding_left').boundingBox())!;
    const applyPadLeftBox = (await screen.getByTestId('apply-padding_left').boundingBox())!;
    const decPadTopBox = (await screen.getByTestId('dec-padding_top').boundingBox())!;
    const applyPadTopBox = (await screen.getByTestId('apply-padding_top').boundingBox())!;
    const applyPadBottomBox = (await screen.getByTestId('apply-padding_bottom').boundingBox())!;
    expect(decPadLeftBox).not.toBeNull();
    expect(applyPadTopBox).not.toBeNull();
    expect(applyPadBottomBox).not.toBeNull();
    expect(Math.abs(decPadLeftBox.y - decPadTopBox.y)).toBeLessThanOrEqual(4);
    expect(applyPadLeftBox.x + applyPadLeftBox.width).toBeLessThanOrEqual(decPadTopBox.x + 1);
    expect(applyPadTopBox.x + applyPadTopBox.width).toBeLessThanOrEqual(960 + 2);
    expect(applyPadBottomBox.x + applyPadBottomBox.width).toBeLessThanOrEqual(960 + 2);

    // Capture 960x640 dark workspace screenshot (showing narrow spacing grid cleanly!)
    saveEvidenceScreenshot(await app.screenshot('wp07-workspace-960x640-dark'), 'workspace-960x640-dark.png');

    // Assert 5: Toggle light theme at 960x640 and capture light screenshot
    const initialThemeLabel = (await themeBtn.textContent()) ?? '';
    if (initialThemeLabel.includes('浅色')) {
      await themeBtn.tap();
      await expect(themeBtn).toContainText('深色');
      saveEvidenceScreenshot(await app.screenshot('wp07-workspace-960x640-light'), 'workspace-960x640-light.png');
      await themeBtn.tap();
      await expect(themeBtn).toContainText('浅色');
    } else {
      saveEvidenceScreenshot(await app.screenshot('wp07-workspace-960x640-light'), 'workspace-960x640-light.png');
    }
  });

  test('renders ADB Command Center at minimum 720x480 with single-indent titlebar, unified bottom status toast, theme toggle, and non-collapsed console', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange: open ADB window from launcher and resize to minimum 720x480
    await openReadyLauncher(app, desktop, screen, truth);
    const mainWin = await desktop.window({ title: 'Android UI Inspector' });
    const adbWin = await desktop.waitForWindow(
      () => screen.getByTestId('launcher-open-adb-window').tap(),
      { timeout: 15_000 },
    );
    expect(await adbWin.title()).toContain('ADB 命令中心');
    await expect(screen.getByTestId('adb-win-device-picker')).toContainText(truth.serial, {
      timeout: 10_000,
    });

    const { pid } = sampleHostRssKb();
    const adbRect = resizeAppWindowByPid(pid, 'ADB 命令中心', 720, 480);
    expect(adbRect.width).toBe(720);
    expect(adbRect.height).toBe(480);

    // Wait for GPUI to settle layout at 720px width
    await expect
      .poll(
        async () => {
          const b = await screen.getByTestId('btn-toggle-theme').boundingBox();
          return b ? b.x + b.width : 9999;
        },
        { timeout: 5_000 },
      )
      .toBeLessThanOrEqual(722);

    // Assert 1: Single-indent titlebar (no 96px double indent), single row, no misleading ⌘, theme toggle present
    const titleEl = screen.getByTestId('adb-window-title');
    const pickerBtn = screen.getByTestId('adb-win-device-picker');
    const termBtn = screen.getByTestId('btn-adb-open-terminal');
    const rescanBtn = screen.getByTestId('btn-adb-rescan-devices');
    const adbThemeBtn = screen.getByTestId('btn-toggle-theme');

    await expect(titleEl).toBeVisible();
    await expect(termBtn).toContainText('交互式终端');
    await expect(termBtn).not.toContainText('⌘');
    await expect(adbThemeBtn).toBeVisible();

    const titleBox = (await titleEl.boundingBox())!;
    const pickerBox = (await pickerBtn.boundingBox())!;
    const termBox = (await termBtn.boundingBox())!;
    const rescanBox = (await rescanBtn.boundingBox())!;
    const themeBox = (await adbThemeBtn.boundingBox())!;

    // Single traffic light gutter is 80px (previously 96px double indent!)
    expect(titleBox.x).toBeGreaterThanOrEqual(74);
    expect(titleBox.x).toBeLessThanOrEqual(88);
    for (const box of [pickerBox, termBox, rescanBox, themeBox]) {
      expect(Math.abs(box.y - titleBox.y)).toBeLessThanOrEqual(10);
      expect(box.x + box.width).toBeLessThanOrEqual(720 + 2);
    }

    // Assert 2: Select multi-param `install` command -> console remains visible (>= 60px tall output area) at 720x480
    await screen.getByTestId('adb-cmd-install').tap();
    const consoleWrap = screen.getByTestId('adb-console-output-wrap');
    await expect(consoleWrap).toBeVisible({ timeout: 5_000 });
    const consoleBox = (await consoleWrap.boundingBox())!;
    expect(consoleBox.height).toBeGreaterThanOrEqual(60);

    // Assert 3: Unified bottom status bar renders toast and auto-dismisses after 3s
    const toastEl = screen.getByTestId('adb-status-toast');
    const summaryEl = screen.getByTestId('adb-status-summary');
    await expect(toastEl).toBeVisible();
    await expect(summaryEl).toBeVisible();
    const toastBox = (await toastEl.boundingBox())!;
    expect(toastBox.y).toBeGreaterThan(consoleBox.y);

    // Switch back to `devices` to copy command preview -> triggers bottom toast, then auto-dismisses
    await screen.getByTestId('adb-cmd-devices').tap();
    await screen.getByTestId('btn-adb-copy-preview').tap();
    await expect(toastEl).toContainText('已复制命令到剪贴板', { timeout: 5_000 });
    await expect(toastEl).not.toContainText('已复制命令到剪贴板', { timeout: 7_000 });

    // Capture dark & light screenshots at 720x480 and verify theme sync back to main window
    saveEvidenceScreenshot(await app.screenshot('wp07-adb-720x480-dark'), 'adb-720x480-dark.png');
    const initialTheme = (await adbThemeBtn.textContent()) ?? '';
    const toggledTheme = initialTheme.includes('浅色') ? '深色' : '浅色';
    await adbThemeBtn.tap();
    await expect(adbThemeBtn).toContainText(toggledTheme);
    saveEvidenceScreenshot(await app.screenshot('wp07-adb-720x480-light'), 'adb-720x480-light.png');

    await mainWin.activate();
    await expect(screen.getByTestId('btn-toggle-theme')).toContainText(toggledTheme, {
      timeout: 5_000,
    });
    // Restore dark theme
    await screen.getByTestId('btn-toggle-theme').tap();
  });

  test('shows Launcher Release readonly badge + accurate count, and unifies Network Window theme toggle, emoji-free pin banner, and 3s toast', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange: ensure both debug and release sample-app are running
    ensureAppRunning(truth.serial, DEFAULT_SAMPLE_RELEASE_PKG);
    ensureAppRunning(truth.serial, DEFAULT_SAMPLE_PKG);

    await app.open();
    const mainWin = await desktop.window({ title: 'Android UI Inspector' });
    expect(await mainWin.title()).toBe('Android UI Inspector');

    const devBtn = deviceButtonBySerial(screen, truth.serial);
    await expect(devBtn).toBeVisible({ timeout: 15_000 });
    await devBtn.tap();

    // Act & Assert 1: Toggle Release visibility on Launcher -> readonly badge + accurate mixed count
    await screen.getByTestId('launcher-toggle-release').tap();
    const releaseProcBtn = processButtonByPkg(screen, DEFAULT_SAMPLE_RELEASE_PKG);
    await expect(releaseProcBtn).toBeVisible({ timeout: 15_000 });
    await expect(releaseProcBtn).toContainText('只读');
    await expect(screen.getByTestId('launcher-proc-count')).toContainText('可调试');
    await expect(screen.getByTestId('launcher-proc-count')).toContainText('只读');

    // Toggle to light theme on Launcher before entering workspace & network window
    const launcherThemeBtn = screen.getByTestId('btn-toggle-theme');
    if (((await launcherThemeBtn.textContent()) ?? '').includes('浅色')) {
      await launcherThemeBtn.tap();
      await expect(launcherThemeBtn).toContainText('深色');
    }

    // Act 2: Connect debug sample-app and open Network window with traffic
    const debugProcBtn = processButtonByPkg(screen, DEFAULT_SAMPLE_PKG);
    await expect(debugProcBtn).toBeVisible({ timeout: 10_000 });
    await debugProcBtn.tap();
    await screen.getByTestId('launcher-start-btn').tap();
    await expect(screen.getByTestId('workspace-mode-badge')).toContainText('探针已挂载', {
      timeout: 20_000,
    });

    const netWin = await desktop.waitForWindow(
      () => screen.getByTestId('btn-open-network-window').tap(),
      { timeout: 15_000 },
    );
    expect(await netWin.title()).toContain('网络请求');

    const counter = screen.getByTestId('net-status-counter');
    let tries = 0;
    await expect
      .poll(
        async () => {
          const text = (await counter.textContent()) ?? '';
          const m = text.match(/(\d+)\s*\/\s*(\d+)\s*条/);
          const total = m ? Number.parseInt(m[2]!, 10) : 0;
          if (total < 2 && tries < 3) {
            tries += 1;
            triggerAppNetworkTraffic(truth.serial, truth.pkg, truth.screenWidth, truth.screenHeight);
          }
          return total;
        },
        { timeout: 25_000, intervals: [500, 1000, 1500] },
      )
      .toBeGreaterThanOrEqual(2);

    // Assert 2: Network window has theme toggle synced to light mode & captures light screenshot
    const netThemeBtn = screen.getByTestId('btn-toggle-theme');
    await expect(netThemeBtn).toContainText('深色');
    saveEvidenceScreenshot(await app.screenshot('wp07-network-light'), 'network-light.png');
    await netThemeBtn.tap();
    await expect(netThemeBtn).toContainText('浅色');

    // Assert 3: Pin shows clean emoji-free banner WITHOUT redundant bottom toast; unpin toast auto-dismisses
    const firstPinBtn = screen.getByRole('button', '固定').first();
    await expect(firstPinBtn).toBeVisible({ timeout: 10_000 });
    await firstPinBtn.tap();
    const pinBanner = screen.getByTestId('net-pin-banner');
    const netToast = screen.getByTestId('net-status-toast');
    await expect(pinBanner).toBeVisible({ timeout: 10_000 });
    await expect(pinBanner).not.toContainText('📌');
    await expect(netToast).not.toContainText('已固定当前视图');
    await expect(netToast).not.toContainText('📌');

    await screen.getByTestId('btn-net-unpin-banner').tap();
    await expect(pinBanner).toBeHidden({ timeout: 10_000 });
    await expect(netToast).toContainText('已取消固定', { timeout: 5_000 });
    await expect(netToast).not.toContainText('已取消固定', { timeout: 7_000 });
  });
});
