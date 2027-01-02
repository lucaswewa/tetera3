// The end-to-end tests (ADR-0007): in Chromium, against Vite's dev server on a port the system
// picks, each page's screenshots compared with its baselines, named by browser and system. A
// test that needs the service starts its own (e2e/api/service.ts, ADR-0022), and the dev
// server sends that test's requests on to it.
import { defineConfig, devices } from '@playwright/test'
import { createServer } from 'node:net'

/** A port the system picks, asked once: the workers inherit it with the environment. */
function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = createServer()
    server.once('error', reject)
    server.listen(0, '127.0.0.1', () => {
      const address = server.address()
      server.close(() =>
        resolve(typeof address === 'object' && address !== null ? address.port : 0),
      )
    })
  })
}

process.env.TETERA_WEB_PORT ??= String(await freePort())
const url = `http://127.0.0.1:${process.env.TETERA_WEB_PORT}`

/**
 * The specs that calibrate, focus, map and take sequences through the service on the simulator.
 * Each of their tests renders the simulated camera's frames on the CPU for a minute or more, and
 * two at once starved each other of frames: an autofocus sweep lost the frames by its focus, and
 * the wizard's range ran past its bound (P1.10's notes, "The simulator's specs, one at a time").
 * They run one at a time, beside the rest.
 */
const SIMULATOR = [
  /[\\/]e2e[\\/]features[\\/]calibration-wizard[\\/]wizard\.spec\.ts$/,
  /[\\/]e2e[\\/]features[\\/]calibrations[\\/][^\\/]+\.spec\.ts$/,
  /[\\/]e2e[\\/]features[\\/]control[\\/](autofocus|double-click)\.spec\.ts$/,
  /[\\/]e2e[\\/]features[\\/]sequence[\\/]sequence\.spec\.ts$/,
  /[\\/]e2e[\\/]features[\\/]slide-scan[\\/]scan\.spec\.ts$/,
  /[\\/]e2e[\\/]checkpoint-c[\\/][^\\/]+\.spec\.ts$/,
  /[\\/]e2e[\\/]checkpoint-d[\\/][^\\/]+\.spec\.ts$/,
]

export default defineConfig({
  testDir: 'e2e',
  forbidOnly: true,
  // Other sessions build while this runs (plan §7.4).
  workers: 2,
  reporter: [['list']],
  use: { ...devices['Desktop Chrome'], baseURL: url, reducedMotion: 'reduce' },
  // A pixel may be off by a level or two and no more; Playwright's own 0.2 let a hairline made a
  // shade darker pass (OScope's finding).
  expect: { toHaveScreenshot: { threshold: 0.01 } },
  projects: [
    { name: 'chromium', testIgnore: SIMULATOR },
    {
      name: 'simulator',
      testMatch: SIMULATOR,
      workers: 1,
      // Its baselines are named as every other's, by browser and system.
      snapshotPathTemplate:
        '{snapshotDir}/{testFileDir}/{testFileName}-snapshots/{arg}-chromium{-snapshotSuffix}{ext}',
    },
  ],
  webServer: {
    command: 'npx vite --host 127.0.0.1',
    url,
    reuseExistingServer: false,
    stdout: 'ignore',
    // Each request goes on to the service its test names, and none to one on 5000.
    env: { TETERA_E2E: '1' },
  },
})
