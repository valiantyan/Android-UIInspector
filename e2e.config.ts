import { defineConfig } from 'e2e';
import { desktop } from '@e2e-dev/desktop';
import {
  resolveIsolatedE2eConfigPath,
  resolveIsolatedE2eExportDir,
} from './tests/isolated-config.ts';

export default defineConfig({
  targets: [
    {
      name: 'desktop',
      platform: 'macos',
      engine: desktop({ physicalInput: true }),
      app: {
        appPath: 'target/e2e/AndroidUIInspector.app',
        bundleId: 'dev.aui.inspector',
        launchArguments: [
          '--config-path',
          resolveIsolatedE2eConfigPath(),
          '--export-dir',
          resolveIsolatedE2eExportDir(),
        ],
      },
    },
  ],
  workers: 1,
  retries: 0,
  trace: 'retain-on-failure',
});
