import { defineConfig } from 'e2e';
import { desktop } from '@e2e-dev/desktop';

export default defineConfig({
  targets: [
    {
      name: 'desktop',
      platform: 'macos',
      engine: desktop({ physicalInput: true }),
      app: {
        appPath: 'target/e2e/AndroidUIInspector.app',
        bundleId: 'dev.aui.inspector',
      },
    },
  ],
  workers: 1,
  retries: 0,
  trace: 'retain-on-failure',
});
