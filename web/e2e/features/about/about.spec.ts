// The About tab in a browser (P1.21), against the service: tetera-server with the simulated stage
// and camera (e2e/api/service.ts). It says the computer and the server as the service's `system`
// Thing does, each device with the extension that provided it, the graphics cards, and the
// backend the server computes on and why: CUDA where this machine's GPU starts, else the CPU, and
// the CPU when TETERA_FORCE_CPU asks. It reads them again once the service is back, and links to
// the source, its issues and the service's API. Then its look in both themes, from facts held
// still by the test, with axe finding nothing.
import AxeBuilder from '@axe-core/playwright'
import type { Page } from '@playwright/test'
import { API_PREFIX, expect, test, type Service } from '../../api/service.js'

type Theme = 'light' | 'dark'

// The server's start in the reader's locale and zone: fixed, for the baselines.
test.use({
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  serviceDevices: { stage: 'sim-stage', camera: 'sim-camera' },
})

/** How long a change of the service's may take to reach the page: a bound, never a wait. */
const CHANGE = 20_000

/** What the `system` Thing says, as far as the tests read it. */
interface Facts {
  hostname: string
  version: string
  extension_api: string
  windows: { name: string; release?: string | null; build: string } | null
  gpus: { name: string; vendor?: string | null; driver?: string | null; memory_bytes: number }[]
  backend: { name: string; why: string }
  data_root: string
  port: number | null
  started: string
  uptime: number
}

/** The About tab, in `theme`, once its heading is shown. */
async function open(page: Page, theme: Theme = 'light') {
  await page.addInitScript(
    (kept) => localStorage.setItem('tetera.look', kept),
    JSON.stringify({ theme, accent: 'magenta' }),
  )
  await page.goto('/#/about')
  await expect(page.getByRole('heading', { level: 1, name: 'About' })).toBeVisible()
}

/** What axe finds on the page. */
async function axe(page: Page) {
  const results = await new AxeBuilder({ page }).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

const view = (page: Page) => page.locator('main .view')
const fact = (page: Page, key: string) => view(page).locator(`[data-fact="${key}"] dd`)
const role = (page: Page, name: string) => view(page).locator(`[data-role="${name}"] dd`)

/** What the service's Thing `thing` says of all its properties, asked straight. */
async function read<T>(service: Service, thing: string): Promise<T> {
  const answer = await fetch(`${service.url}${API_PREFIX}/${thing}/properties`)
  expect(answer.ok).toBe(true)
  return (await answer.json()) as T
}

/** `text` as the page writes a reason: a capital first, and a full stop last. */
const sentence = (text: string) => {
  const first = text.charAt(0).toUpperCase() + text.slice(1)
  return /[.!?…]$/.test(first) ? first : `${first}.`
}

/** The backend's name, as the page says it. */
const backendSaid = (name: string) =>
  name === 'cuda' ? 'CUDA, on the graphics card' : 'The processor (CPU)'

/** Waits until the page's connection finds the service gone, as P1.10's store has it. */
async function away(page: Page) {
  await expect
    .poll(
      () => page.evaluate("import('/src/api/store.ts').then((m) => m.useConnectionStore().state)"),
      { timeout: CHANGE },
    )
    .not.toBe('connected')
}

/** The graphics cards' names, as the page lists them. */
const cards = (page: Page) => fact(page, 'gpus').locator('li strong')

test('says the computer and the server as the service does', async ({ page, service }) => {
  await open(page)
  const facts = await read<Facts>(service, 'system')
  await expect(fact(page, 'hostname')).toHaveText(facts.hostname)
  const windows =
    facts.windows === null
      ? 'Not known'
      : `${facts.windows.name}${facts.windows.release ? ` ${facts.windows.release}` : ''}, build ${facts.windows.build}`
  await expect(fact(page, 'windows')).toHaveText(windows)
  await expect(fact(page, 'version')).toHaveText(`Version ${facts.version}`)
  await expect(fact(page, 'extension-api')).toHaveText(`Version ${facts.extension_api}`)
  await expect(fact(page, 'data-root')).toHaveText(facts.data_root)
  await expect(fact(page, 'port')).toHaveText(String(service.port))
  await expect(fact(page, 'running')).toHaveText(/^Since .+, for \d+ /)
})

test('says each device, the extension that provided it, and how it is', async ({
  page,
  service,
}) => {
  await open(page)
  const { extensions, registered } = await read<{
    extensions: { id: string; name: string; version: string }[]
    registered: { what: string; id: string; by: string }[]
  }>(service, 'extensions')
  for (const [name, kind] of [
    ['stage', 'sim-stage'],
    ['camera', 'sim-camera'],
  ] as const) {
    const by = registered.find((one) => one.what === 'device' && one.id === kind)?.by
    const from = extensions.find((one) => one.id === by)
    expect(from).toBeDefined()
    await expect(role(page, name)).toHaveText(
      `${kind}, from ${from?.name} ${from?.version}: Healthy`,
    )
  }
  await expect(role(page, 'objective')).toHaveText('None configured')
  await expect(role(page, 'illumination')).toHaveText('None configured')
})

test('says the graphics cards, and what the server computes on and why', async ({
  page,
  service,
}) => {
  await open(page)
  const facts = await read<Facts>(service, 'system')
  await expect(fact(page, 'backend')).toHaveText(backendSaid(facts.backend.name))
  await expect(fact(page, 'why')).toHaveText(sentence(facts.backend.why))
  if (facts.gpus.length === 0) await expect(fact(page, 'gpus')).toHaveText('None found')
  else await expect(cards(page)).toHaveText(facts.gpus.map((gpu) => gpu.name))
})

test('says the server computes on the CPU when TETERA_FORCE_CPU asks', async ({
  page,
  service,
}) => {
  // The service started again with the variable set: its process alone has it.
  await service.stop()
  process.env.TETERA_FORCE_CPU = '1'
  try {
    await service.restart()
  } finally {
    delete process.env.TETERA_FORCE_CPU
  }
  await open(page)
  const facts = await read<Facts>(service, 'system')
  expect(facts.backend.name).toBe('cpu')
  await expect(fact(page, 'backend')).toHaveText('The processor (CPU)')
  await expect(fact(page, 'why')).toHaveText('The CPU, as TETERA_FORCE_CPU asks.')
  await expect(view(page).locator('[data-fact="backend"]')).toHaveAttribute('data-backend', 'cpu')
})

test('reads the service again once it is back', async ({ page, service }) => {
  await open(page)
  const before = service.port
  await expect(fact(page, 'port')).toHaveText(String(before))
  await service.stop()
  await away(page)
  await service.restart()
  // Started again, the service listens on another port, and says so.
  expect(service.port).not.toBe(before)
  await expect(fact(page, 'port')).toHaveText(String(service.port), { timeout: CHANGE })
})

test('links to the source, to its issues, and to the service’s API', async ({ page, service }) => {
  expect(service.running).toBe(true)
  await open(page)
  const links = view(page).locator('[data-part="links"] a')
  await expect(links).toHaveText([
    'The source code (opens in a new tab)',
    'Report a problem (opens in a new tab)',
    'The service’s API (opens in a new tab)',
  ])
  await expect(links.nth(0)).toHaveAttribute('href', 'https://github.com/lucaswewa/tetera3')
  await expect(links.nth(1)).toHaveAttribute('href', 'https://github.com/lucaswewa/tetera3/issues')
  const docs = await links.nth(2).getAttribute('href')
  expect(new URL(docs ?? '').pathname).toBe('/docs')
  // The service serves its API's documentation there.
  expect((await page.request.get(docs ?? '')).ok()).toBe(true)
})

/** The facts the look shows: the laptop's, held still. */
const STILL: Facts = {
  hostname: 'LAB-MICROSCOPE-2',
  version: '0.1.0',
  extension_api: '1.0.0-alpha.2',
  windows: { name: 'Windows 11 Pro', release: '26H2', build: '26300.10251' },
  gpus: [
    {
      name: 'Intel(R) Iris(R) Xe Graphics',
      vendor: 'Intel Corporation',
      driver: '30.0.101.1368',
      memory_bytes: 1_073_741_824,
    },
    {
      name: 'NVIDIA GeForce RTX 3070 Ti Laptop GPU',
      vendor: 'NVIDIA',
      driver: '32.0.16.2124',
      memory_bytes: 8_589_934_592,
    },
  ],
  backend: {
    name: 'cuda',
    why:
      'CUDA on the NVIDIA GeForce RTX 3070 Ti Laptop GPU, device 0: compute capability 8.6, ' +
      '8.0 GiB, a driver of CUDA 13.5, NVRTC 13.5 compiling for sm_86',
  },
  data_root: 'C:\\ProgramData\\Tetera',
  port: 5000,
  started: '2026-12-23T09:00:00Z',
  uptime: 3_600_000,
}

/** The devices and their extensions, held still. */
const STATUS = {
  level: 'degraded',
  devices: [
    { role: 'stage', kind: 'sim-stage', level: 'healthy', reasons: [], since: STILL.started },
    {
      role: 'camera',
      kind: 'sim-camera',
      level: 'degraded',
      reasons: ['disconnected: the cable came out'],
      since: STILL.started,
    },
  ],
  jobs: [],
  lock: { holder: null, waiting: [] },
  at: STILL.started,
}
const EXTENSIONS = {
  extensions: [
    { id: 'tetera.sim-stage', name: 'The simulated stage', version: '0.1.0', extension_api: '^1' },
    {
      id: 'tetera.sim-camera',
      name: 'The simulated camera',
      version: '0.1.0',
      extension_api: '^1',
    },
  ],
  registered: [
    { what: 'device', id: 'sim-camera', version: null, by: 'tetera.sim-camera' },
    { what: 'device', id: 'sim-stage', version: null, by: 'tetera.sim-stage' },
  ],
}

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in ${theme}`, () => {
    test('the tab looks as its baselines, and axe finds nothing', async ({ page, service }) => {
      expect(service.running).toBe(true)
      await page.route(`**${API_PREFIX}/system/properties`, (route) =>
        route.fulfill({ json: STILL }),
      )
      await page.route(`**${API_PREFIX}/extensions/properties`, (route) =>
        route.fulfill({ json: EXTENSIONS }),
      )
      await page.route(`**${API_PREFIX}/status/status`, (route) => route.fulfill({ json: STATUS }))
      await open(page, theme)
      await expect(fact(page, 'hostname')).toHaveText('LAB-MICROSCOPE-2')
      await expect(fact(page, 'running')).toHaveText('Since 23 Dec 2026, 09:00:00, for 1 h')
      await expect(role(page, 'camera')).toHaveText(
        'sim-camera, from The simulated camera 0.1.0: Degraded',
      )
      await page.mouse.move(1279, 799)
      await expect(view(page)).toHaveScreenshot(`about-${theme}.png`)
      await view(page).evaluate((scrolled) => scrolled.scrollTo(0, scrolled.scrollHeight))
      await expect(view(page)).toHaveScreenshot(`about-end-${theme}.png`)
      await axe(page)
    })
  })
}
