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
  projects: [{ name: 'chromium' }],
  webServer: {
    command: 'npx vite --host 127.0.0.1',
    url,
    reuseExistingServer: false,
    stdout: 'ignore',
    // Each request goes on to the service its test names, and none to one on 5000.
    env: { TETERA_E2E: '1' },
  },
})
