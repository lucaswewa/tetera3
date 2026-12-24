// The Settings tab in a browser (P1.28), against the service: tetera-server with the simulated
// stage and camera (e2e/api/service.ts), through the dev server.
//
// This browser's preferences, Display's and Stage control's, persist across a reload, and the
// tabs they change change too: the theme and the accent the whole app's, the rail's switch
// agreeing with the select; the live image off in the View tab and in Camera; the Control tab's
// steps, and the way its presses go. The microscope's settings are its own: the stage's axes
// counted the other way, kept when this browser forgets its own and across a restart; the
// camera's exposure; a picture laid on the simulated slide, and a file that isn't one refused;
// the data root and the port, as the service says them. Then each section's look in both themes,
// what changes from one run to the next masked, and the simulation's confirmation to home the
// stage, with axe finding nothing in any. Each wait is for what the page shows, or for what the
// service says, never for a time.
import { crc32, deflateSync } from 'node:zlib'
import AxeBuilder from '@axe-core/playwright'
import type { Locator, Page } from '@playwright/test'
import { API_PREFIX, expect, test, type Service } from '../../api/service.js'

type Theme = 'light' | 'dark'

test.use({
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  serviceDevices: { stage: 'sim-stage', camera: 'sim-camera' },
})

/**
 * The first wait after the page opens: the dev server may be transforming the tab's modules for
 * the first time, and the service starting its devices, so it is never the tightest.
 */
const FIRST_LOAD = { timeout: 30_000 }

/** How the tab is opened: at which section, and in which theme, kept before the page loads. */
interface Opening {
  readonly section?: string
  /** The look kept before each load; none, and the page keeps what it is given. */
  readonly theme?: Theme
}

/**
 * The Settings tab at `section`, against `service`, once the service has described its Things: the
 * pane lists Simulation only then. With `theme`, the look is kept before every load, as the
 * baselines want it; without, what the page chooses is kept across a reload.
 */
async function open(page: Page, service: Service, { section, theme }: Opening = {}) {
  expect(service.running).toBe(true)
  if (theme !== undefined) {
    await page.addInitScript(
      (kept) => localStorage.setItem('tetera.look', kept),
      JSON.stringify({ theme, accent: 'magenta' }),
    )
  }
  await page.goto(section === undefined ? '/#/settings' : `/#/settings/${section}`)
  await described(page)
}

/** The service's Things described, as the pane lists Simulation only once they are. */
async function described(page: Page) {
  await expect(sectionLink(page, 'Simulation')).toBeVisible(FIRST_LOAD)
}

/** What axe finds on the page, or only in `within`, for what hides the rest, as a dialog does. */
async function axe(page: Page, within?: string) {
  const builder = new AxeBuilder({ page })
  const results = await (within === undefined ? builder : builder.include(within)).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

/** What the service says of `property` of `thing`, asked straight. */
async function read(service: Service, thing: string, property: string): Promise<unknown> {
  const answer = await fetch(`${service.url}${API_PREFIX}/${thing}/${property}`)
  return answer.json()
}

/** A PNG of `width` × `height` grey pixels, as a file to upload. */
function png(width: number, height: number): Buffer {
  const chunk = (type: string, data: Buffer) => {
    const body = Buffer.concat([Buffer.from(type, 'latin1'), data])
    const length = Buffer.alloc(4)
    length.writeUInt32BE(data.length)
    const check = Buffer.alloc(4)
    check.writeUInt32BE(crc32(body))
    return Buffer.concat([length, body, check])
  }
  const header = Buffer.alloc(13)
  header.writeUInt32BE(width, 0)
  header.writeUInt32BE(height, 4)
  header.writeUInt8(8, 8) // eight bits a channel
  header.writeUInt8(2, 9) // red, green and blue
  const row = Buffer.alloc(1 + width * 3, 0x80)
  row.writeUInt8(0, 0) // no filter
  const pixels = Buffer.concat(Array.from({ length: height }, () => row))
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(pixels)),
    chunk('IEND', Buffer.alloc(0)),
  ])
}

const view = (page: Page) => page.locator('main .view')
const html = (page: Page) => page.locator('html')
const section = (page: Page) => page.locator('.settings-tab .section')
const heading = (page: Page) => section(page).locator('#settings-section-title')
const sectionLink = (page: Page, name: string) =>
  page
    .getByRole('navigation', { name: 'Settings’ sections' })
    .getByRole('link', { name, exact: true })
const tab = (page: Page, name: string) =>
  page.getByRole('navigation', { name: 'Tabs' }).getByRole('link', { name, exact: true })
const button = (within: Page | Locator, name: string) =>
  within.getByRole('button', { name, exact: true })
const group = (page: Page, name: string) => page.getByRole('group', { name, exact: true })
const switchOf = (within: Locator, name: string) =>
  within.getByRole('switch', { name, exact: true })
const themeSelect = (page: Page) => page.getByRole('combobox', { name: 'Theme', exact: true })
const streamSwitch = (page: Page) =>
  page.getByRole('switch', { name: 'Turn the live image off', exact: true })

/** Chooses `name` in the theme's select. */
async function chooseTheme(page: Page, name: string) {
  await themeSelect(page).click()
  await page.getByRole('option', { name, exact: true }).click()
  await expect(themeSelect(page)).toHaveText(name)
}

test.describe('this browser’s preferences', () => {
  test('Display’s persist across a reload, and the whole app takes them', async ({
    page,
    service,
  }) => {
    await open(page, service)
    await expect(heading(page)).toHaveText('Display')
    await expect(themeSelect(page)).toHaveText('As the computer is')
    await chooseTheme(page, 'Dark')
    await expect(html(page)).toHaveAttribute('data-theme', 'dark')
    await page.getByRole('radio', { name: 'Fern green', exact: true }).check()
    await expect(html(page)).toHaveAttribute('data-accent', 'fern')
    await streamSwitch(page).click()
    await expect(streamSwitch(page)).toBeChecked()

    await page.reload()
    await described(page)
    await expect(themeSelect(page)).toHaveText('Dark')
    await expect(page.getByRole('radio', { name: 'Fern green', exact: true })).toBeChecked()
    await expect(streamSwitch(page)).toBeChecked()
    await expect(html(page)).toHaveAttribute('data-theme', 'dark')
    await expect(html(page)).toHaveAttribute('data-accent', 'fern')
    // The rail's switch agrees, and the live image is off in Camera and in the View tab.
    await expect(button(page, 'Use the light theme')).toBeVisible()
    await sectionLink(page, 'Camera').click()
    await expect(section(page).locator('.live-image').getByRole('status')).toHaveText(
      'The live image is turned off.',
    )
    await tab(page, 'View').click()
    await expect(page.locator('.live-image').getByRole('status')).toHaveText(
      'The live image is turned off.',
    )
    await expect(button(page, 'Turn the live image on')).toBeVisible()
  })

  test('the rail’s switch and the theme’s select turn the same theme, and the computer’s comes back', async ({
    page,
    service,
  }) => {
    await page.emulateMedia({ colorScheme: 'dark' })
    await open(page, service)
    await expect(themeSelect(page)).toHaveText('As the computer is')
    await expect(html(page)).not.toHaveAttribute('data-theme')
    // The computer is dark, so the rail's switch offers the light theme.
    await button(page, 'Use the light theme').click()
    await expect(html(page)).toHaveAttribute('data-theme', 'light')
    await expect(themeSelect(page)).toHaveText('Light')
    await chooseTheme(page, 'As the computer is')
    await expect(html(page)).not.toHaveAttribute('data-theme')
    await expect(button(page, 'Use the light theme')).toBeVisible()
    await page.reload()
    await described(page)
    await expect(themeSelect(page)).toHaveText('As the computer is')
    await expect(html(page)).not.toHaveAttribute('data-theme')
  })

  test('Stage control’s persist across a reload, and the Control tab moves by them', async ({
    page,
    service,
  }) => {
    await open(page, service, { section: 'stage-control' })
    const steps = group(page, 'Step per press')
    const x = steps.getByLabel('x', { exact: true })
    await expect(x).toHaveValue('100')
    await x.fill('250')
    await x.press('Enter')
    const presses = group(page, 'A press moves the other way')
    await switchOf(presses, 'y').click()
    await expect(switchOf(presses, 'y')).toBeChecked()

    await page.reload()
    await described(page)
    await expect(x).toHaveValue('250')
    await expect(switchOf(presses, 'y')).toBeChecked()
    await expect(switchOf(presses, 'x')).not.toBeChecked()

    // The Control tab: a step of 250 µm in x, and up the other way in y.
    await tab(page, 'Control').click()
    const axis = (name: string) => page.locator(`.where [data-axis="${name}"]`)
    await expect(axis('x')).toHaveText('x 0.0', FIRST_LOAD)
    const pad = page.getByRole('group', { name: 'Move the stage' })
    await button(pad, 'Move right').click()
    await expect(axis('x')).toHaveText('x 250.0')
    await button(pad, 'Move up').click()
    await expect(axis('y')).toHaveText('y 100.0')
  })
})

test.describe('the microscope’s settings', () => {
  test('the stage’s axes are its own: kept as this browser forgets its own, and across a restart', async ({
    page,
    service,
  }) => {
    await open(page, service, { section: 'stage' })
    const axes = group(page, 'Counted the other way')
    await expect(switchOf(axes, 'z')).toBeEnabled()
    await expect(switchOf(axes, 'z')).not.toBeChecked()
    await switchOf(axes, 'z').click()
    await expect
      .poll(() => read(service, 'stage', 'axis_inverted'))
      .toEqual({ x: false, y: false, z: true })
    await expect(switchOf(axes, 'z')).toBeChecked()
    await expect(section(page)).toContainText('They are read when the server starts')

    // This browser's own way for a press, in Stage control.
    await sectionLink(page, 'Stage control').click()
    const presses = group(page, 'A press moves the other way')
    await switchOf(presses, 'y').click()
    await expect(switchOf(presses, 'y')).toBeChecked()

    // This browser forgets its own; the microscope keeps its, across a restart too.
    await page.evaluate(() => localStorage.clear())
    await service.restart()
    await page.reload()
    await described(page)
    await expect(switchOf(presses, 'y')).not.toBeChecked()
    await sectionLink(page, 'Stage').click()
    await expect(switchOf(axes, 'z')).toBeChecked()
    await expect(switchOf(axes, 'x')).not.toBeChecked()
  })

  test('the camera’s are written as they are typed, beside a small live image', async ({
    page,
    service,
  }) => {
    await open(page, service, { section: 'camera' })
    const exposure = section(page).getByLabel('Exposure', { exact: true })
    await expect(exposure).toHaveValue('10')
    await expect(section(page).locator('.live-image')).toHaveAttribute('data-status', 'live')
    await expect(page.getByRole('img', { name: 'The live image, small' })).toBeVisible()
    await expect(section(page)).toContainText('its settings are read when the server starts')
    await exposure.fill('20')
    await exposure.press('Enter')
    await expect.poll(() => read(service, 'camera', 'exposure')).toBe(20)
    await page.reload()
    await described(page)
    await expect(exposure).toHaveValue('20')
  })

  test('a picture is laid on the simulated slide, and a file that isn’t one is refused', async ({
    page,
    service,
  }) => {
    await open(page, service, { section: 'simulation' })
    const file = section(page).getByLabel('A picture to lay on the slide', { exact: true })
    const lay = button(section(page), 'Lay it on the slide')
    await expect(lay).toBeDisabled()
    await file.setInputFiles({ name: 'slide.png', mimeType: 'image/png', buffer: png(64, 48) })
    await lay.click()
    const laid = section(page).locator('.said .notice')
    await expect(laid).toContainText('Laid on the slide')
    await expect(laid).toContainText('slide.png, 64 × 48 pixels.')
    await expect
      .poll(() => read(service, 'simulation', 'sample_image'))
      .toMatchObject({ name: 'slide.png', width: 64, height: 48 })
    await expect.poll(() => read(service, 'simulation', 'sample_type')).toBe('image')
    await expect(section(page).locator('.panel-column')).toContainText('slide.png')

    await file.setInputFiles({
      name: 'notes.txt',
      mimeType: 'text/plain',
      buffer: Buffer.from('Not a picture.'),
    })
    await lay.click()
    const refused = section(page).locator('.upload > .notice')
    await expect(refused).toContainText('The picture wasn’t laid')
    await expect(laid).toHaveCount(0)
    await expect
      .poll(() => read(service, 'simulation', 'sample_image'))
      .toMatchObject({ name: 'slide.png' })
  })

  test('the data root and the port are as the service says them', async ({ page, service }) => {
    await open(page, service, { section: 'system' })
    const dataRoot = await read(service, 'system', 'data_root')
    expect(dataRoot).toBe(service.folder)
    await expect(section(page).locator('dd.data-root')).toHaveText(service.folder)
    await expect(section(page).locator('dd.port')).toHaveText(String(service.port))
    await expect(section(page).locator('input, button, select, textarea')).toHaveCount(0)
  })
})

/** Each section, what shows it drawn, and what changes from one run to the next. */
const SECTIONS: readonly {
  readonly id: string
  readonly title: string
  readonly ready: (page: Page, service: Service) => Promise<void>
  readonly masked?: readonly string[]
}[] = [
  {
    id: 'display',
    title: 'Display',
    ready: async (page) => {
      await expect(page.getByRole('radio', { name: 'Magenta (default)' })).toBeChecked()
    },
  },
  {
    id: 'stage-control',
    title: 'Stage control',
    ready: async (page) => {
      await expect(group(page, 'Step per press').getByLabel('z', { exact: true })).toHaveValue('5')
    },
  },
  {
    id: 'stage',
    title: 'Stage',
    ready: async (page) => {
      await expect(switchOf(group(page, 'Counted the other way'), 'z')).toBeEnabled()
      await expect(section(page).getByRole('heading', { name: 'X', exact: true })).toBeVisible()
    },
  },
  {
    id: 'camera',
    title: 'Camera',
    ready: async (page) => {
      await expect(section(page).getByLabel('Exposure', { exact: true })).toHaveValue('10')
      await expect(section(page).locator('.live-image')).toHaveAttribute('data-status', 'live')
    },
    masked: ['.live-image'],
  },
  {
    id: 'simulation',
    title: 'Simulation',
    ready: async (page) => {
      await expect(button(section(page), 'Lay it on the slide')).toBeDisabled()
      await expect(
        section(page).getByRole('heading', { name: 'Sample', exact: true }),
      ).toBeVisible()
    },
  },
  {
    id: 'system',
    title: 'System',
    ready: async (page, service) => {
      await expect(section(page).locator('dd.port')).toHaveText(String(service.port))
    },
    masked: ['dd.data-root', 'dd.port'],
  },
]

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in the ${theme} theme`, () => {
    for (const shown of SECTIONS) {
      test(`${shown.title} looks as its baseline, and axe finds nothing`, async ({
        page,
        service,
      }) => {
        await open(page, service, { section: shown.id, theme })
        await expect(heading(page)).toHaveText(shown.title)
        await shown.ready(page, service)
        await page.mouse.move(0, 0)
        const mask = (shown.masked ?? []).map((selector) => page.locator(selector))
        await expect(view(page)).toHaveScreenshot(`settings-${shown.id}-${theme}.png`, { mask })
        await axe(page)
      })
    }

    test('the confirmation to home the stage looks as its baseline, and axe finds nothing', async ({
      page,
      service,
    }) => {
      await open(page, service, { section: 'simulation', theme })
      await button(section(page), 'Home the stage').click()
      const asked = page.getByRole('dialog')
      await expect(asked).toContainText('The stage moves to its home. Home it?')
      await page.mouse.move(0, 0)
      await expect(asked).toHaveScreenshot(`home-the-stage-${theme}.png`)
      await axe(page, '[role="dialog"]')
      await button(asked, 'Cancel').click()
      await expect(asked).toBeHidden()
    })
  })
}
