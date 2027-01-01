import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { type Desktop, describe, test as base } from '@e2e-dev/desktop';
import { type App, type Screen, expect } from 'e2e';
import {
  DEFAULT_SAMPLE_PKG,
  type DeviceGroundTruth,
  connectWorkspace,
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
  resolveIsolatedE2eExportDir,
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
  await expect(screen.getByTestId('net-capture-status')).toContainText('采集中', {
    timeout: 10_000,
  });

  // Trigger deterministic local loopback HTTP traffic (or dynamic wm-size swipe for custom AUI_E2E_PKG)
  const counter = screen.getByTestId('net-status-counter');
  let triggerAttempts = 0;
  let capturedCount = 0;
  await expect
    .poll(
      async () => {
        const text = (await counter.textContent()) ?? '';
        const match = text.match(/(\d+)\s*\/\s*(\d+)\s*条/);
        capturedCount = match ? Number.parseInt(match[2]!, 10) : 0;
        if (capturedCount < minRecords && triggerAttempts < 3) {
          triggerAttempts += 1;
          triggerAppNetworkTraffic(truth.serial, truth.pkg, truth.screenWidth, truth.screenHeight);
        }
        return capturedCount;
      },
      { timeout: 25_000, intervals: [500, 1000, 1500] },
    )
    .toBeGreaterThanOrEqual(minRecords);

  return capturedCount;
}

describe('Network cURL standalone window E2E', { platforms: ['macos'] }, () => {
  test('pins list to prevent live drift, shows URL-only card expanding full cURL on click, copies cURL, and expands collapsible JSON tree on response click', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    const capturedCount = await openNetworkWindowWithTraffic(app, desktop, screen, truth, 3);
    expect(capturedCount).toBeGreaterThanOrEqual(3);

    // Act 1: Pause capture briefly to assert URL-only card collapse & copy cURL before pinning,
    // then pin the top card into the sticky dock (which auto-expands its response pane).
    await screen.getByTestId('btn-net-pause').tap();
    await expect(screen.getByTestId('net-capture-status')).toContainText('已暂停', {
      timeout: 10_000,
    });

    const firstUrlCard = screen
      .getByRole('button', /^(GET|POST|PUT|DELETE|PATCH|HEAD)\s+https?:\/\//i)
      .first();
    await expect(firstUrlCard).toBeVisible({ timeout: 10_000 });
    const firstCopyBtn = screen.getByRole('button', '复制 cURL').first();
    await expect(firstCopyBtn).toBeVisible();
    const firstRespBtn = screen.getByRole('button', '查看结果').first();
    await expect(firstRespBtn).toBeVisible();

    await expect(screen.getByRole('group', '完整 cURL')).toBeHidden();
    await expect(screen.getByText('响应结果')).toBeHidden();

    // Act 2: Copy cURL while URL card is collapsed -> clipboard contains full reproducible cURL without Content-Length
    await firstCopyBtn.tap();
    await expect(screen.getByTestId('net-status-toast')).toContainText('已复制 cURL', {
      timeout: 10_000,
    });
    const copiedCurl = readClipboard();
    expect(copiedCurl).toContain('curl --request ');
    expect(copiedCurl).toMatch(/https?:\/\//);
    expect(copiedCurl.toLowerCase()).not.toContain('content-length:');
    await expect(screen.getByRole('group', '完整 cURL')).toBeHidden();

    // Act 3: Click URL card to expand full cURL, then click again to collapse
    await firstUrlCard.tap();
    await expect(screen.getByRole('group', '完整 cURL')).toBeVisible({ timeout: 10_000 });
    await firstUrlCard.tap();
    await expect(screen.getByRole('group', '完整 cURL')).toBeHidden({ timeout: 10_000 });

    // Pin top card -> sticky dock appears with auto-expanded response pane, then unpin before lower card JSON check
    const firstPinBtn = screen.getByRole('button', '固定').first();
    await expect(firstPinBtn).toBeVisible({ timeout: 10_000 });
    await firstPinBtn.tap();
    await expect(screen.getByTestId('net-pin-banner')).toBeVisible({ timeout: 10_000 });
    await expect(screen.getByTestId('net-pin-dock')).toBeVisible({ timeout: 10_000 });
    await expect(screen.getByRole('button', '已固定').first()).toBeVisible();
    await screen.getByTestId('btn-net-unpin-banner').tap();
    await expect(screen.getByTestId('net-pin-banner')).toBeHidden({ timeout: 10_000 });

    // Act 4: Filter to a JSON API endpoint and verify headers + collapsible JSON tree
    const searchBox = screen.getByRole('textbox', '模糊搜索接口 URL（如 messages/unread）...');
    const apiFilter = truth.pkg === DEFAULT_SAMPLE_PKG ? 'workspace/tokens' : 'api/';
    await searchBox.fill(apiFilter);
    await screen.getByTestId('btn-net-only-matches').tap();

    const apiRespBtn = screen.getByRole('button', '查看结果').first();
    await expect(apiRespBtn).toBeVisible({ timeout: 10_000 });
    const apiRespBtnBox = await apiRespBtn.boundingBox();
    expect(apiRespBtnBox).not.toBeNull();
    const copyBtns = screen.getByRole('button', '复制 cURL');
    const copyCount = await copyBtns.count();
    let apiCopyBtn = copyBtns.first();
    let matchedRow = false;
    for (let i = 0; i < copyCount; i++) {
      const candidate = copyBtns.nth(i);
      const box = await candidate.boundingBox();
      if (box && Math.abs(box.y - apiRespBtnBox!.y) <= 12) {
        apiCopyBtn = candidate;
        matchedRow = true;
        break;
      }
    }
    expect(matchedRow).toBe(true);
    await apiCopyBtn.tap();
    const apiCopiedCurl = readClipboard();
    expect(apiCopiedCurl).toContain('curl --request ');
    expect(apiCopiedCurl).toContain("--header '");
    if (truth.pkg === DEFAULT_SAMPLE_PKG) {
      expect(apiCopiedCurl).toContain('X-Demo-App: AuroraStudio/1.0.0');
      expect(apiCopiedCurl).toContain('Accept: application/json');
    }

    await apiRespBtn.tap();
    await expect(screen.getByText('响应结果')).toBeVisible({ timeout: 10_000 });

    const rootJsonNode = screen.getByRole('button', /^JSON 节点 /).first();
    await expect(rootJsonNode).toBeVisible({ timeout: 10_000 });
    await expect(rootJsonNode).toContainText(/keys|items/);
    await rootJsonNode.tap();
    await expect(screen.getByRole('button', '全部展开').first()).toBeVisible();
    await screen.getByRole('button', '全部展开').first().tap();
    const respScrollArea = screen.getByRole('group', '响应内容滚动区').first();
    await expect(respScrollArea).toBeVisible({ timeout: 10_000 });
    const respBox = await respScrollArea.boundingBox();
    expect(respBox).not.toBeNull();
    expect(respBox!.height).toBeGreaterThan(20);
    expect(respBox!.height).toBeLessThanOrEqual(580);

    // Verify zero-copy JsonTape leaf click-to-copy and background "复制结果" pretty formatting
    const firstJsonLeaf = screen.getByRole('button', /^复制字段值 /).first();
    await expect(firstJsonLeaf).toBeVisible({ timeout: 10_000 });
    await firstJsonLeaf.tap();
    await expect(screen.getByTestId('net-status-toast')).toContainText('已复制 JSON 值', {
      timeout: 10_000,
    });
    expect(readClipboard().length).toBeGreaterThan(0);

    const copyRespBtn = screen.getByRole('button', '复制结果').first();
    await expect(copyRespBtn).toBeVisible({ timeout: 10_000 });
    await copyRespBtn.tap();
    await expect(screen.getByTestId('net-status-toast')).toContainText('已复制响应结果', {
      timeout: 10_000,
    });
    const copiedResp = readClipboard();
    expect(copiedResp).toContain('\n');
    const parsedCopied = JSON.parse(copiedResp) as Record<string, unknown>;
    expect(Object.keys(parsedCopied).length).toBeGreaterThan(0);

    await expect(screen.getByRole('button', '全部收起').first()).toBeVisible();
    await screen.getByRole('button', '全部收起').first().tap();
    await expect(rootJsonNode).toContainText(/keys|items/, { timeout: 10_000 });
    await screen.getByRole('button', '收起结果').first().tap();
    await expect(screen.getByText('响应结果')).toBeHidden({ timeout: 10_000 });

    // Act 5: Clear search and resume capture
    await screen.getByTestId('btn-net-clear-search').tap();
    await screen.getByTestId('btn-net-pause').tap();
    await expect(screen.getByTestId('net-capture-status')).toContainText('采集中', {
      timeout: 10_000,
    });
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
  });

  test('searches strictly by URL, highlights matched cards, rejects non-URL headers, and jumps via quick-jump controls', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    const totalCaptured = await openNetworkWindowWithTraffic(app, desktop, screen, truth, 2);
    expect(totalCaptured).toBeGreaterThanOrEqual(2);
    await screen.getByTestId('btn-net-pause').tap();
    await expect(screen.getByTestId('net-capture-status')).toContainText('已暂停', {
      timeout: 10_000,
    });

    const firstTrigger = screen
      .getByRole('button', /^(GET|POST|PUT|DELETE|PATCH|HEAD)\s+https?:\/\//i)
      .first();
    await expect(firstTrigger).toBeVisible({ timeout: 10_000 });
    const triggerLabel = (await firstTrigger.textContent()) ?? '';
    const urlMatch = triggerLabel.match(/https?:\/\/[^/\s]+(\/[^?\s]*)/i);
    expect(urlMatch).not.toBeNull();
    const pathSegments = (urlMatch![1] ?? '').split('/').filter((s) => s.length > 0);
    const urlQuery =
      pathSegments.length >= 2
        ? `${pathSegments[pathSegments.length - 2]} ${pathSegments[pathSegments.length - 1]}`
        : pathSegments[0] ?? 'api';
    expect(urlQuery.length).toBeGreaterThan(0);

    const searchBox = screen.getByRole('textbox', '模糊搜索接口 URL（如 messages/unread）...');
    await expect(searchBox).toBeVisible();

    // Act & Assert 1: Header-only value (`AuroraStudio/1.0.0` sent in X-Demo-App) MUST NOT match URL search
    await searchBox.fill('AuroraStudio/1.0.0');
    await expect(screen.getByTestId('net-search-match-count')).toContainText('0 命中', {
      timeout: 10_000,
    });
    await expect(screen.getByRole('status', /^匹配/)).toBeHidden();

    // Act & Assert 2: URL substring matches and highlights target card
    await searchBox.fill(urlQuery);
    const matchCountBadge = screen.getByTestId('net-search-match-count');
    await expect(matchCountBadge).toContainText('1 / ', { timeout: 10_000 });
    await expect(screen.getByRole('status', /^匹配 1\//)).toBeVisible({ timeout: 10_000 });
    await expect(screen.getByTestId('btn-net-jump-match')).toBeVisible();
    await expect(screen.getByTestId('btn-net-prev-match')).toBeVisible();
    await expect(screen.getByTestId('btn-net-next-match')).toBeVisible();

    const badgeText = (await matchCountBadge.textContent()) ?? '';
    const countParts = badgeText.match(/1\s*\/\s*(\d+)/);
    expect(countParts).not.toBeNull();
    const matchTotal = Number.parseInt(countParts![1]!, 10);
    expect(matchTotal).toBeGreaterThanOrEqual(1);

    // Act & Assert 3: Quick-jump next/prev and direct jump
    if (matchTotal >= 2) {
      await screen.getByTestId('btn-net-next-match').tap();
      await expect(matchCountBadge).toContainText(`2 / ${matchTotal}`, { timeout: 10_000 });
      await screen.getByTestId('btn-net-prev-match').tap();
      await expect(matchCountBadge).toContainText(`1 / ${matchTotal}`, { timeout: 10_000 });
    }
    await screen.getByTestId('btn-net-jump-match').tap();
    await expect(screen.getByRole('status', /^匹配 1\//)).toBeVisible();

    // Act & Assert 4: Toggle "仅看匹配" filters displayed rows to exactly matchTotal
    await screen.getByTestId('btn-net-only-matches').tap();
    await expect(screen.getByTestId('net-status-counter')).toContainText(`${matchTotal} / `, {
      timeout: 10_000,
    });

    // Act & Assert 5: Clear search and resume capture
    await screen.getByTestId('btn-net-clear-search').tap();
    await expect(matchCountBadge).toBeHidden({ timeout: 10_000 });
    await expect(screen.getByRole('status', /^匹配/)).toBeHidden();
    await screen.getByTestId('btn-net-pause').tap();
    await expect(screen.getByTestId('net-capture-status')).toContainText('采集中', {
      timeout: 10_000,
    });
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
  });

  test('exports captured requests to real JSON, TXT, and Excel files on disk and verifies menu options and file contents', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange: Capture deterministic batch (includes 200 GET/POST + 500 error on sample-app)
    const totalCaptured = await openNetworkWindowWithTraffic(app, desktop, screen, truth, 4);
    expect(totalCaptured).toBeGreaterThanOrEqual(4);
    await screen.getByTestId('btn-net-pause').tap();
    await expect(screen.getByTestId('net-capture-status')).toContainText('已暂停', {
      timeout: 10_000,
    });

    const counterText = (await screen.getByTestId('net-status-counter').textContent()) ?? '';
    const countMatch = counterText.match(/(\d+)\s*\/\s*(\d+)\s*条/);
    expect(countMatch).not.toBeNull();
    const frozenTotal = Number.parseInt(countMatch![2]!, 10);
    expect(frozenTotal).toBeGreaterThanOrEqual(4);

    const exportDir = resolveIsolatedE2eExportDir();
    const exportBtn = screen.getByTestId('btn-net-export');
    const toast = screen.getByTestId('net-status-toast');
    const revealBtn = screen.getByTestId('btn-net-reveal-export');

    // Act & Assert 1: Export menu shows all/success/failed and hides export-visible when unfiltered/unpinned
    await expect(exportBtn).toBeVisible({ timeout: 10_000 });
    await exportBtn.tap();
    await expect(screen.getByTestId('net-export-menu')).toBeVisible({ timeout: 10_000 });
    await expect(screen.getByTestId('btn-net-export-visible')).toBeHidden();
    await expect(screen.getByTestId('btn-net-export-all')).toContainText(`${frozenTotal} 条`);
    if (truth.pkg === DEFAULT_SAMPLE_PKG) {
      await expect(screen.getByTestId('btn-net-export-success')).toContainText(/[1-9]\d*\s*条/);
      await expect(screen.getByTestId('btn-net-export-failed')).toContainText(/[1-9]\d*\s*条/);
    }

    // Act & Assert 2: Export JSON to disk and verify schema & captured URLs
    await screen.getByTestId('btn-net-export-fmt-json').tap();
    await screen.getByTestId('btn-net-export-all').tap();
    await expect(toast).toContainText(`已导出 ${frozenTotal} 条请求至`, { timeout: 10_000 });
    await expect(toast).toContainText('.json');
    await expect(revealBtn).toBeVisible();

    const jsonFiles = readdirSync(exportDir).filter((f) => f.endsWith('.json'));
    expect(jsonFiles.length).toBe(1);
    const parsed = JSON.parse(readFileSync(path.join(exportDir, jsonFiles[0]!), 'utf8')) as Array<{
      method: string;
      url: string;
      curl: string;
      request_headers: Array<{ name: string; value: string }>;
      result: string | null;
    }>;
    expect(Array.isArray(parsed)).toBe(true);
    expect(parsed.length).toBe(frozenTotal);
    expect(parsed[0]!.method).toMatch(/^(GET|POST|PUT|DELETE|PATCH|HEAD)$/);
    expect(parsed[0]!.url).toMatch(/^https?:\/\//);
    expect(parsed[0]!.curl).toContain('curl --request ');
    expect(Array.isArray(parsed[0]!.request_headers)).toBe(true);

    // Act & Assert 3: Export TXT to disk and verify sections
    await exportBtn.tap();
    await expect(screen.getByTestId('net-export-menu')).toBeVisible({ timeout: 10_000 });
    await screen.getByTestId('btn-net-export-fmt-txt').tap();
    await screen.getByTestId('btn-net-export-all').tap();
    await expect(toast).toContainText('.txt', { timeout: 10_000 });

    const txtFiles = readdirSync(exportDir).filter((f) => f.endsWith('.txt'));
    expect(txtFiles.length).toBe(1);
    const txtContent = readFileSync(path.join(exportDir, txtFiles[0]!), 'utf8');
    expect(txtContent).toContain('[Request Headers]');
    expect(txtContent).toContain('[cURL]');
    expect(txtContent).toContain('curl --request ');
    expect(txtContent).toContain('[Result]');

    // Act & Assert 4: Export Excel (.xlsx) to disk and verify valid ZIP/OOXML magic header
    await exportBtn.tap();
    await expect(screen.getByTestId('net-export-menu')).toBeVisible({ timeout: 10_000 });
    await screen.getByTestId('btn-net-export-fmt-xlsx').tap();
    await screen.getByTestId('btn-net-export-all').tap();
    await expect(toast).toContainText('.xlsx', { timeout: 10_000 });

    const xlsxFiles = readdirSync(exportDir).filter((f) => f.endsWith('.xlsx'));
    expect(xlsxFiles.length).toBe(1);
    const xlsxBuf = readFileSync(path.join(exportDir, xlsxFiles[0]!));
    expect(xlsxBuf.length).toBeGreaterThan(100);
    expect(xlsxBuf[0]).toBe(0x50); // 'P'
    expect(xlsxBuf[1]).toBe(0x4b); // 'K'
    expect(xlsxBuf[2]).toBe(0x03);
    expect(xlsxBuf[3]).toBe(0x04);

    // Act & Assert 5: Method filter & pin both reveal "导出当前可见"
    await screen.getByTestId('net-filter-GET').tap();
    await exportBtn.tap();
    await expect(screen.getByTestId('btn-net-export-visible')).toBeVisible({ timeout: 10_000 });
    await exportBtn.tap();
    await expect(screen.getByTestId('net-export-menu')).toBeHidden({ timeout: 10_000 });

    await screen.getByTestId('net-filter-全部').tap();
    await screen.getByRole('button', '固定').first().tap();
    await expect(screen.getByTestId('net-pin-banner')).toBeVisible({ timeout: 10_000 });
    await exportBtn.tap();
    await expect(screen.getByTestId('btn-net-export-visible')).toBeVisible({ timeout: 10_000 });
    await exportBtn.tap();
    await expect(screen.getByTestId('net-export-menu')).toBeHidden({ timeout: 10_000 });

    await screen.getByTestId('btn-net-unpin-banner').tap();
    await expect(screen.getByTestId('net-pin-banner')).toBeHidden({ timeout: 10_000 });
    await screen.getByTestId('btn-net-pause').tap();
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
  });
});
