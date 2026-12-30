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
  readonly pkg: string;
  readonly pid: number;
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

function readClipboard(): string {
  return execFileSync('pbpaste', [], { encoding: 'utf8', timeout: 5_000 });
}

function resolveDeviceTruth(): DeviceTruth {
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
  const pkg = process.env.AUI_E2E_PKG ?? 'com.example.app.wsdebug';
  let pid = readPid(serial, pkg);
  if (pid === null) {
    runAdb(['-s', serial, 'shell', 'monkey', '-p', pkg, '-c', 'android.intent.category.LAUNCHER', '1']);
    pid = readPid(serial, pkg);
  }
  if (pid === null) {
    throw new Error(`Target debuggable app ${pkg} is not running on ${serial}`);
  }
  return { serial, pkg, pid };
}

const test = base.extend<{ truth: DeviceTruth }>({
  truth: async ({}, use) => {
    const hostBefore = snapshotHostConfig();
    resetIsolatedE2eConfig();
    try {
      const truth = resolveDeviceTruth();
      expect(truth.serial.length).toBeGreaterThan(0);
      expect(truth.pid).toBeGreaterThan(0);
      await use(truth);
    } finally {
      cleanupIsolatedE2eConfig();
      const hostAfter = snapshotHostConfig();
      expect(hostAfter).toEqual(hostBefore);
    }
  },
});

async function openNetworkWindowWithTraffic(
  app: { open: () => Promise<void> },
  desktop: {
    window: (w: { title: string | RegExp }) => Promise<{ title: () => Promise<string> }>;
    waitForWindow: (
      trigger: () => Promise<void>,
      opts?: { readonly timeout?: number },
    ) => Promise<{ title: () => Promise<string> }>;
  },
  screen: { getByTestId: (id: string) => any },
  truth: DeviceTruth,
  minRecords: number,
): Promise<number> {
  await app.open();
  const mainWin = await desktop.window({ title: 'Android UI Inspector' });
  expect(await mainWin.title()).toBe('Android UI Inspector');

  await expect(screen.getByTestId('launcher-dev-0')).toContainText(truth.serial, { timeout: 15_000 });
  await expect(screen.getByTestId('launcher-proc-0')).toContainText(truth.pkg, { timeout: 15_000 });
  await screen.getByTestId('launcher-start-btn').tap();
  await expect(screen.getByTestId('workspace-mode-badge')).toContainText('探针已挂载', {
    timeout: 20_000,
  });

  const netWin = await desktop.waitForWindow(
    () => screen.getByTestId('btn-open-network-window').tap(),
    { timeout: 15_000 },
  );
  expect(await netWin.title()).toContain('网络请求');
  await expect(screen.getByTestId('net-capture-status')).toContainText('采集中', {
    timeout: 10_000,
  });

  // Trigger real app network traffic if fewer than minRecords are buffered so far
  const counter = screen.getByTestId('net-status-counter');
  let swiped = false;
  let capturedCount = 0;
  await expect
    .poll(
      async () => {
        const text = (await counter.textContent()) ?? '';
        const match = text.match(/(\d+)\s*\/\s*(\d+)\s*条/);
        capturedCount = match ? Number.parseInt(match[2]!, 10) : 0;
        if (capturedCount < minRecords && !swiped) {
          swiped = true;
          runAdb(['-s', truth.serial, 'shell', 'input', 'swipe', '540', '600', '540', '1600', '300']);
        }
        return capturedCount;
      },
      { timeout: 25_000, intervals: [500, 1000, 1500] },
    )
    .toBeGreaterThanOrEqual(minRecords);

  return capturedCount;
}

describe('Network cURL standalone window E2E', () => {
  test('pins list to prevent live drift, shows URL-only card expanding full cURL on click, copies cURL, and expands collapsible JSON tree on response click', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange
    const capturedCount = await openNetworkWindowWithTraffic(app, desktop, screen, truth, 1);
    expect(capturedCount).toBeGreaterThanOrEqual(1);

    // Act 1: Pin the top card while live capture is still running so incoming requests cannot push cards off screen
    const firstPinBtn = screen.getByRole('button', '固定').first();
    await expect(firstPinBtn).toBeVisible({ timeout: 10_000 });
    await firstPinBtn.tap();
    await expect(screen.getByTestId('net-pin-banner')).toBeVisible({ timeout: 10_000 });
    await expect(screen.getByRole('button', '已固定').first()).toBeVisible();

    const firstUrlCard = screen
      .getByRole('button', /^(GET|POST|PUT|DELETE|PATCH|HEAD)\s+https?:\/\//i)
      .first();
    await expect(firstUrlCard).toBeVisible({ timeout: 10_000 });
    const firstCopyBtn = screen.getByRole('button', '复制 cURL').first();
    await expect(firstCopyBtn).toBeVisible();
    const firstRespBtn = screen.getByRole('button', '查看结果').first();
    await expect(firstRespBtn).toBeVisible();

    // Default state: full cURL group and response panel are both collapsed/hidden
    await expect(screen.getByRole('group', '完整 cURL')).toBeHidden();
    await expect(screen.getByText('响应结果')).toBeHidden();

    // Act 2: Copy cURL while URL card is still collapsed -> clipboard still contains full multi-line cURL
    await firstCopyBtn.tap();
    await expect(screen.getByTestId('net-status-toast')).toContainText('已复制 cURL', {
      timeout: 10_000,
    });
    const copiedCurl = readClipboard();
    expect(copiedCurl).toContain('curl --request ');
    expect(copiedCurl).toMatch(/https?:\/\//);
    await expect(screen.getByRole('group', '完整 cURL')).toBeHidden();

    // Act 3: Click URL card to expand full cURL, then click again to collapse back to URL-only
    await firstUrlCard.tap();
    await expect(screen.getByRole('group', '完整 cURL')).toBeVisible({ timeout: 10_000 });
    await firstUrlCard.tap();
    await expect(screen.getByRole('group', '完整 cURL')).toBeHidden({ timeout: 10_000 });

    // Act 4: Filter to a JSON API endpoint while pinned and verify wire-level cURL headers and collapsible JSON tree
    const searchBox = screen.getByRole('textbox', '模糊搜索接口 URL（如 messages/unread）...');
    await searchBox.fill('api/');
    await screen.getByTestId('btn-net-only-matches').tap();
    // Pick the first completed `api/` card and copy cURL from that exact same row (avoiding Pending cards without wire Host header)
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
    expect(apiCopiedCurl).toMatch(/--header 'Host:\s*\S+'/i);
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
    expect(respBox!.height).toBeLessThanOrEqual(400);
    await expect(screen.getByRole('button', '全部收起').first()).toBeVisible();
    await screen.getByRole('button', '全部收起').first().tap();
    await expect(rootJsonNode).toContainText(/keys|items/, { timeout: 10_000 });
    await screen.getByRole('button', '收起结果').first().tap();
    await expect(screen.getByText('响应结果')).toBeHidden({ timeout: 10_000 });

    // Act 5: Clear search and unpin via top banner restores live sync
    await screen.getByTestId('btn-net-clear-search').tap();
    await screen.getByTestId('btn-net-unpin-banner').tap();
    await expect(screen.getByTestId('net-pin-banner')).toBeHidden({ timeout: 10_000 });

    // Target app remains alive
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
  });

  test('searches strictly by URL, highlights matched cards, rejects non-URL headers, and jumps via quick-jump controls', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange: Ensure at least 2 captured requests exist, then pause capture to freeze count deterministically
    const totalCaptured = await openNetworkWindowWithTraffic(app, desktop, screen, truth, 2);
    expect(totalCaptured).toBeGreaterThanOrEqual(2);
    await screen.getByTestId('btn-net-pause').tap();
    await expect(screen.getByTestId('net-capture-status')).toContainText('已暂停', {
      timeout: 10_000,
    });

    // Derive space-separated URL path tokens from the top card so URLs with `//` still match reliably
    const firstTrigger = screen
      .getByRole('button', /^(GET|POST|PUT|DELETE|PATCH|HEAD)\s+https?:\/\//i)
      .first();
    await expect(firstTrigger).toBeVisible({ timeout: 10_000 });
    const triggerLabel = (await firstTrigger.textContent()) ?? '';
    const urlMatch = triggerLabel.match(/https?:\/\/[^/\s]+(\/[^?\s]*)/i);
    expect(urlMatch).not.toBeNull();
    const pathSegments = (urlMatch![1] ?? '')
      .split('/')
      .filter((s) => s.length > 0);
    const urlQuery =
      pathSegments.length >= 2
        ? `${pathSegments[pathSegments.length - 2]} ${pathSegments[pathSegments.length - 1]}`
        : pathSegments[0] ?? 'api';
    expect(urlQuery.length).toBeGreaterThan(0);

    const searchBox = screen.getByRole('textbox', '模糊搜索接口 URL（如 messages/unread）...');
    await expect(searchBox).toBeVisible();

    // Act & Assert 1: Header-only keyword must NOT match (URL-only search invariant)
    await searchBox.fill('dev-build-version');
    await expect(screen.getByTestId('net-search-match-count')).toContainText('0 命中', {
      timeout: 10_000,
    });
    await expect(screen.getByRole('status', /^🔍 匹配/)).toBeHidden();

    // Act & Assert 2: URL substring matches and highlights the target card with quick-jump controls
    await searchBox.fill(urlQuery);
    const matchCountBadge = screen.getByTestId('net-search-match-count');
    await expect(matchCountBadge).toContainText('1 / ', { timeout: 10_000 });
    await expect(screen.getByRole('status', /^🔍 匹配 1\//)).toBeVisible({ timeout: 10_000 });
    await expect(screen.getByTestId('btn-net-jump-match')).toBeVisible();
    await expect(screen.getByTestId('btn-net-prev-match')).toBeVisible();
    await expect(screen.getByTestId('btn-net-next-match')).toBeVisible();

    const badgeText = (await matchCountBadge.textContent()) ?? '';
    const countParts = badgeText.match(/1\s*\/\s*(\d+)/);
    expect(countParts).not.toBeNull();
    const matchTotal = Number.parseInt(countParts![1]!, 10);
    expect(matchTotal).toBeGreaterThanOrEqual(1);

    // Act & Assert 3: Quick-jump next/prev and direct jump button work
    if (matchTotal >= 2) {
      await screen.getByTestId('btn-net-next-match').tap();
      await expect(matchCountBadge).toContainText(`2 / ${matchTotal}`, { timeout: 10_000 });
      await screen.getByTestId('btn-net-prev-match').tap();
      await expect(matchCountBadge).toContainText(`1 / ${matchTotal}`, { timeout: 10_000 });
    }
    await screen.getByTestId('btn-net-jump-match').tap();
    await expect(screen.getByRole('status', /^🔍 匹配 1\//)).toBeVisible();

    // Act & Assert 4: Toggle "仅看匹配" filters displayed rows to exactly matchTotal
    await screen.getByTestId('btn-net-only-matches').tap();
    await expect(screen.getByTestId('net-status-counter')).toContainText(`${matchTotal} / `, {
      timeout: 10_000,
    });

    // Act & Assert 5: Clear search restores full timeline, removes highlights, and resume capture works
    await screen.getByTestId('btn-net-clear-search').tap();
    await expect(matchCountBadge).toBeHidden({ timeout: 10_000 });
    await expect(screen.getByRole('status', /^🔍 匹配/)).toBeHidden();
    await screen.getByTestId('btn-net-pause').tap();
    await expect(screen.getByTestId('net-capture-status')).toContainText('采集中', {
      timeout: 10_000,
    });
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
  });

  test('opens export dropdown with all/success/failed options and shows export-visible only when filtered or pinned', async ({
    app,
    desktop,
    screen,
    truth,
  }) => {
    // Arrange: Open network window with at least 1 captured request and pause for deterministic counts
    const totalCaptured = await openNetworkWindowWithTraffic(app, desktop, screen, truth, 1);
    expect(totalCaptured).toBeGreaterThanOrEqual(1);
    await screen.getByTestId('btn-net-pause').tap();
    await expect(screen.getByTestId('net-capture-status')).toContainText('已暂停', {
      timeout: 10_000,
    });

    const counterText = (await screen.getByTestId('net-status-counter').textContent()) ?? '';
    const countMatch = counterText.match(/(\d+)\s*\/\s*(\d+)\s*条/);
    expect(countMatch).not.toBeNull();
    const frozenTotal = Number.parseInt(countMatch![2]!, 10);
    expect(frozenTotal).toBeGreaterThanOrEqual(1);

    // Act & Assert 1: Unfiltered & unpinned -> menu shows format switcher (JSON/TXT/Excel) + all/success/failed and hides visible option
    const exportBtn = screen.getByTestId('btn-net-export');
    await expect(exportBtn).toBeVisible({ timeout: 10_000 });
    await exportBtn.tap();
    await expect(screen.getByTestId('net-export-menu')).toBeVisible({ timeout: 10_000 });
    await expect(screen.getByTestId('btn-net-export-fmt-json')).toBeVisible();
    await expect(screen.getByTestId('btn-net-export-fmt-txt')).toBeVisible();
    await expect(screen.getByTestId('btn-net-export-fmt-xlsx')).toBeVisible();
    // Switching export format keeps the popover open
    await screen.getByTestId('btn-net-export-fmt-xlsx').tap();
    await expect(screen.getByTestId('net-export-menu')).toBeVisible();
    await screen.getByTestId('btn-net-export-fmt-txt').tap();
    await expect(screen.getByTestId('net-export-menu')).toBeVisible();
    await screen.getByTestId('btn-net-export-fmt-json').tap();
    await expect(screen.getByTestId('btn-net-export-visible')).toBeHidden();
    await expect(screen.getByTestId('btn-net-export-all')).toContainText(`${frozenTotal} 条`);
    await expect(screen.getByTestId('btn-net-export-success')).toBeVisible();
    await expect(screen.getByTestId('btn-net-export-failed')).toBeVisible();

    // Tapping trigger again dismisses the popover cleanly
    await exportBtn.tap();
    await expect(screen.getByTestId('net-export-menu')).toBeHidden({ timeout: 10_000 });

    // Act & Assert 2: Method filter active -> menu reveals "导出当前可见" at the top
    await screen.getByTestId('net-filter-GET').tap();
    await exportBtn.tap();
    await expect(screen.getByTestId('net-export-menu')).toBeVisible({ timeout: 10_000 });
    await expect(screen.getByTestId('btn-net-export-visible')).toBeVisible();
    await exportBtn.tap();
    await expect(screen.getByTestId('net-export-menu')).toBeHidden({ timeout: 10_000 });

    // Act & Assert 3: Reset filter and Pin a card -> menu still reveals "导出当前可见"
    await screen.getByTestId('net-filter-全部').tap();
    await screen.getByRole('button', '固定').first().tap();
    await expect(screen.getByTestId('net-pin-banner')).toBeVisible({ timeout: 10_000 });
    await exportBtn.tap();
    await expect(screen.getByTestId('btn-net-export-visible')).toBeVisible({ timeout: 10_000 });
    await exportBtn.tap();
    await expect(screen.getByTestId('net-export-menu')).toBeHidden({ timeout: 10_000 });

    // Cleanup: Unpin and resume capture
    await screen.getByTestId('btn-net-unpin-banner').tap();
    await expect(screen.getByTestId('net-pin-banner')).toBeHidden({ timeout: 10_000 });
    await screen.getByTestId('btn-net-pause').tap();
    expect(readPid(truth.serial, truth.pkg)).toBe(truth.pid);
  });
});
