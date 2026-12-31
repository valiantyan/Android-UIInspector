import { type Desktop, describe, test as base } from '@e2e-dev/desktop';
import { type App, type Screen, expect } from 'e2e';
import {
  type DeviceGroundTruth,
  connectWorkspace,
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
    try {
      const truth = resolveDeviceGroundTruth();
      expect(truth.serial.length).toBeGreaterThan(0);
      expect(truth.pid).toBeGreaterThan(0);
      await use(truth);
    } finally {
      cleanupIsolatedE2eConfig();
      cleanupIsolatedE2eExportDir();
      const hostAfter = snapshotHostConfig();
      expect(hostAfter).toEqual(hostBefore);
    }
  },
});

async function openNetworkWindowWithTraffic(
  app: App,
  desktop: Desktop,
  screen: Screen,
  truth: DeviceGroundTruth,
  minRecords: number,
): Promise<number> {
  await connectWorkspace(app, desktop, screen, truth);
  const netWin = await desktop.waitForWindow(
    () => screen.getByTestId('btn-open-network-window').tap(),
    { timeout: 15_000 },
  );
  expect(await netWin.title()).toContain('网络请求');

  const counter = screen.getByTestId('net-status-counter');
  let tries = 0;
  let captured = 0;
  await expect
    .poll(
      async () => {
        const text = (await counter.textContent()) ?? '';
        const m = text.match(/(\d+)\s*\/\s*(\d+)\s*条/);
        captured = m ? Number.parseInt(m[2]!, 10) : 0;
        if (captured < minRecords && tries < 3) {
          tries += 1;
          triggerAppNetworkTraffic(truth.serial, truth.pkg, truth.screenWidth, truth.screenHeight);
        }
        return captured;
      },
      { timeout: 25_000, intervals: [500, 1000, 1500] },
    )
    .toBeGreaterThanOrEqual(minRecords);
  return captured;
}

describe('Network sticky pin dock & adaptive response height (Task 0019)', { platforms: ['macos'] }, () => {
  test('docks pinned request at top with auto-expanded full-height response, supports maximize/restore, streams live traffic below without drift, survives filters, replaces on new pin, and unpins cleanly', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange: capture at least 3 live requests
    const initialCount = await openNetworkWindowWithTraffic(app, desktop, screen, truth, 3);
    expect(initialCount).toBeGreaterThanOrEqual(3);

    // Act 1: Pin first request -> sticky dock appears at top with auto-expanded response & divider
    await screen.getByRole('button', '固定').first().tap();

    const dock = screen.getByTestId('net-pin-dock');
    const banner = screen.getByTestId('net-pin-banner');
    const divider = screen.getByTestId('net-pin-dock-divider');
    const maxBtn = screen.getByTestId('btn-pin-maximize');
    const curlToggleBtn = screen.getByTestId('btn-pin-toggle-curl');
    const unpinBtn = screen.getByTestId('btn-net-unpin-banner');

    await expect(dock).toBeVisible({ timeout: 10_000 });
    await expect(banner).toBeVisible();
    await expect(divider).toBeVisible();
    await expect(maxBtn).toBeVisible();
    await expect(curlToggleBtn).toBeVisible();
    await expect(unpinBtn).toBeVisible();

    // Auto-expanded response heading & scroll area inside sticky dock
    await expect(screen.getByText('响应结果')).toBeVisible({ timeout: 10_000 });
    const pinnedRespScroll = screen.getByRole('group', '响应内容滚动区').first();
    await expect(pinnedRespScroll).toBeVisible({ timeout: 10_000 });

    const initialBannerBox = (await banner.boundingBox())!;
    const initialDockBox = (await dock.boundingBox())!;
    const initialRespBox = (await pinnedRespScroll.boundingBox())!;
    expect(initialDockBox.height).toBeGreaterThanOrEqual(240);

    // Act 2: One-click Maximize expands sticky dock & response viewport significantly (> 380px dock), Restore returns
    await maxBtn.tap();
    await expect(maxBtn).toContainText('还原', { timeout: 5_000 });
    const maxDockBox = (await dock.boundingBox())!;
    const maxRespBox = (await pinnedRespScroll.boundingBox())!;
    expect(maxDockBox.height).toBeGreaterThan(initialDockBox.height + 100);
    expect(maxRespBox.height).toBeGreaterThan(initialRespBox.height + 90);
    expect(maxDockBox.height).toBeGreaterThan(420);

    await maxBtn.tap();
    await expect(maxBtn).toContainText('放大', { timeout: 5_000 });
    const restoredDockBox = (await dock.boundingBox())!;
    expect(Math.abs(restoredDockBox.height - initialDockBox.height)).toBeLessThanOrEqual(8);

    // Act 3: Toggle compact cURL inside sticky dock and collapse again
    await curlToggleBtn.tap();
    await expect(curlToggleBtn).toContainText('收起 cURL', { timeout: 5_000 });
    await expect(screen.getByRole('group', '完整 cURL')).toBeVisible({ timeout: 5_000 });
    await curlToggleBtn.tap();
    await expect(curlToggleBtn).toContainText('cURL', { timeout: 5_000 });

    // Act 4: Trigger live traffic while pinned -> lower stream updates live AND sticky banner never shifts!
    const counter = screen.getByTestId('net-status-counter');
    const beforeLiveText = (await counter.textContent()) ?? '';
    const beforeLiveMatch = beforeLiveText.match(/(\d+)\s*\/\s*(\d+)\s*条/);
    const beforeShown = beforeLiveMatch ? Number.parseInt(beforeLiveMatch[1]!, 10) : 0;

    triggerAppNetworkTraffic(truth.serial, truth.pkg, truth.screenWidth, truth.screenHeight);
    await expect
      .poll(
        async () => {
          const text = (await counter.textContent()) ?? '';
          const m = text.match(/(\d+)\s*\/\s*(\d+)\s*条/);
          return m ? Number.parseInt(m[1]!, 10) : 0;
        },
        { timeout: 20_000, intervals: [500, 1000] },
      )
      .toBeGreaterThan(beforeShown);

    const afterLiveBannerBox = (await banner.boundingBox())!;
    expect(Math.abs(afterLiveBannerBox.y - initialBannerBox.y)).toBeLessThanOrEqual(2);

    // Act 5: Non-matching search + "仅看匹配" empties lower list but NEVER hides sticky pinned dock
    const searchBox = screen.getByRole('textbox', '模糊搜索接口 URL（如 messages/unread）...');
    await searchBox.fill('__aui_no_such_endpoint_0019__');
    await screen.getByTestId('btn-net-only-matches').tap();
    await expect(counter).toContainText('0 / ', { timeout: 10_000 });
    await expect(dock).toBeVisible();
    await expect(banner).toBeVisible();
    await screen.getByTestId('btn-net-clear-search').tap();

    // Act 6: Pinning another unpinned request in lower list cleanly replaces single pinned slot
    const otherPinBtn = screen.getByRole('button', '固定').first();
    await expect(otherPinBtn).toBeVisible({ timeout: 10_000 });
    await otherPinBtn.tap();
    await expect(dock).toBeVisible();
    await expect(banner).toBeVisible();

    // Act 7: Unpin closes sticky dock cleanly and shows confirmation toast
    await unpinBtn.tap();
    await expect(dock).toBeHidden({ timeout: 10_000 });
    await expect(banner).toBeHidden({ timeout: 10_000 });
    await expect(screen.getByTestId('net-status-toast')).toContainText('已取消固定', {
      timeout: 5_000,
    });
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
  });
});
