// Settings › Extensions in a browser (P2.17), against the service: tetera-server with the
// simulated stage and camera (e2e/api/service.ts), through the dev server, and packages the
// test kit's seeding bin makes from the extension fixtures (./packages.ts).
//
// A package uploaded is listed, waiting for a restart, with the server's reason, and where the
// service can't be restarted from here, why; started again where it runs, as the section says,
// it is loaded. A file that isn't a package is refused as it is uploaded, by its guard, and one
// its loader refuses at the start says why. One installed is disabled, enabled, removed and kept,
// and replaced by another version, which the next start loads. The live view's node is chosen,
// refused at the parameter the preview names, and cleared, as the service says. Then the
// section's look in both themes, the live image masked, and the restart's confirmation, offered
// as power would offer it where the service is installed, with axe finding nothing in any. Each
// wait is for what the page shows, or for what the service says, never for a time.
import AxeBuilder from '@axe-core/playwright'
import type { Locator, Page } from '@playwright/test'
import { API_PREFIX, expect, test, type Service } from '../../api/service.js'
import { ABI_TWO, NUMBERS, abiTwo, installed, numbers, packageFile } from './packages.js'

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

/**
 * The first wait after the service starts again: the page finds it at its new port, and reads
 * the packages again within the 5 s it reads them every, so it is never the tightest either.
 */
const BACK = { timeout: 30_000 }

/** The section at its address, against `service`, in `theme` if given, once it can upload. */
async function open(page: Page, service: Service, theme?: Theme) {
  expect(service.running).toBe(true)
  if (theme !== undefined) {
    await page.addInitScript(
      (kept) => localStorage.setItem('tetera.look', kept),
      JSON.stringify({ theme, accent: 'magenta' }),
    )
  }
  await page.goto('/#/settings/extensions')
  await expect(heading(page)).toHaveText('Extensions', FIRST_LOAD)
  await expect(chooser(page)).toBeEnabled(FIRST_LOAD)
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

/** Power's actions, as the service says them. */
interface PowerActions {
  actions: { action: string; unavailable: string | null }[]
}

/** Why power says the service can't be restarted from here, as every test's service says. */
async function unrestartable(service: Service): Promise<string> {
  const actions = (await read(service, 'power', 'actions')) as PowerActions
  const why = actions.actions.find((one) => one.action === 'restart_service')?.unavailable
  if (typeof why !== 'string' || why === '') {
    throw new Error('the test’s service says it can be restarted from here: no test restarts one')
  }
  return why
}

/**
 * The restart offered as power offers it where the server runs as the service: every test's
 * service runs in a console, where it isn't, and its power makes every action a dry run.
 */
async function offerTheRestart(page: Page) {
  await page.route(`**${API_PREFIX}/power/actions`, async (route) => {
    const answer = await route.fetch()
    const actions = (await answer.json()) as PowerActions
    for (const one of actions.actions) {
      if (one.action === 'restart_service') one.unavailable = null
    }
    await route.fulfill({ response: answer, json: actions })
  })
}

/** The service stopped, and started again where it runs, as a person would. */
async function restartedWhereItRuns(service: Service) {
  await service.stop()
  await service.restart()
}

const view = (page: Page) => page.locator('main .view')
const section = (page: Page) => page.locator('.settings-tab .section')
const heading = (page: Page) => section(page).locator('#settings-section-title')
const part = (page: Page, id: string) => section(page).locator(`[aria-labelledby="${id}"]`)
const listedPart = (page: Page) => part(page, 'extensions-installed')
const uploadPart = (page: Page) => part(page, 'extensions-install')
const livePart = (page: Page) => part(page, 'extensions-live-node')
const restartPart = (page: Page) => section(page).locator('.restart')
const chooser = (page: Page) =>
  uploadPart(page).getByLabel('A package, a .tetx file', { exact: true })
const row = (page: Page, id: string) => listedPart(page).locator(`[data-extension="${id}"]`)
const start = (row: Locator, which: 'now' | 'next') => row.locator(`[data-start="${which}"] dd`)
const button = (within: Page | Locator, name: string) =>
  within.getByRole('button', { name, exact: true })
const field = (within: Locator, name: string) => within.getByLabel(name, { exact: true })

/** `file` chosen and installed with the section's upload. */
async function upload(page: Page, file: string | Parameters<Locator['setInputFiles']>[0]) {
  await chooser(page).setInputFiles(file)
  await button(uploadPart(page), 'Install it').click()
}

test.describe('a package', () => {
  test('uploaded is listed, waiting for a restart, and once the service starts again, loaded', async ({
    page,
    service,
  }) => {
    const file = await packageFile(service, numbers())
    await open(page, service)
    await expect(listedPart(page)).toContainText('No package is installed.')
    await upload(page, file)
    const said = uploadPart(page).locator('.notice')
    await expect(said).toContainText('Installed')
    await expect(said).toContainText('Numbers 0.1.0 is installed, for the next start.')

    const listed = row(page, NUMBERS)
    await expect(listed.locator('h4')).toHaveText('Numbers')
    await expect(listed.locator('.version')).toHaveText('0.1.0')
    await expect(listed.locator('.by')).toHaveText('Example · MIT OR Apache-2.0 · Rust library')
    await expect(listed.locator('[data-provides="nodes"] dd')).toHaveText(
      'numbers.add, numbers.fail, numbers.panic, numbers.scale, numbers.sum, numbers.tally',
    )
    await expect(listed.locator('.waits')).toHaveText('Waits for a restart')
    await expect(start(listed, 'now')).toHaveText('Not installed yet')
    await expect(start(listed, 'next')).toHaveText('Loads it')
    // What waits, in the server's words, and why the service can't be restarted from here.
    await expect(restartPart(page).locator('[data-reason]')).toHaveText([
      'org.example.numbers 0.1.0 is installed: it loads at the next start.',
    ])
    await expect(restartPart(page).locator('[data-unavailable]')).toHaveText(
      `The service can’t be restarted from here: ${await unrestartable(service)}.`,
    )
    await expect(button(restartPart(page), 'Restart the service…')).toHaveCount(0)
    await axe(page)

    await restartedWhereItRuns(service)
    await expect(start(listed, 'now')).toHaveText('Loaded', BACK)
    await expect(listed.locator('.waits')).toHaveCount(0)
    await expect(listed.locator('[data-start="next"]')).toHaveCount(0)
    await expect(restartPart(page)).toHaveCount(0)
    expect(await read(service, 'extensions', 'plan')).toEqual([
      { id: NUMBERS, version: '0.1.0', does: 'load', guard: null, why: null },
    ])
  })

  test('that isn’t one is refused as it is uploaded, by its guard, and nothing is installed', async ({
    page,
    service,
  }) => {
    await open(page, service)
    await upload(page, {
      name: 'notes.tetx',
      mimeType: 'application/octet-stream',
      buffer: Buffer.from('not a zip at all'),
    })
    const refused = uploadPart(page).locator('.notice[data-guard]')
    await expect(refused).toHaveAttribute('data-guard', 'zip')
    await expect(refused).toContainText('The package wasn’t installed')
    await expect(refused).toContainText('the package is refused by its zip guard: ')
    await expect(listedPart(page)).toContainText('No package is installed.')
    expect(await read(service, 'extensions', 'installed')).toEqual([])
    await axe(page)
  })

  test('its loader refuses at the start says why, and nothing waits', async ({ page, service }) => {
    await installed(service, abiTwo())
    await open(page, service)
    const refused = row(page, ABI_TWO)
    await expect(start(refused, 'now')).toContainText('Refused: ', FIRST_LOAD)
    await expect(start(refused, 'now')).toContainText(
      'is built for ABI 2, and this Tetera loads ABI 1',
    )
    // The next start would refuse it again: it doesn't wait.
    await expect(refused.locator('.waits')).toHaveCount(0)
    await expect(restartPart(page)).toHaveCount(0)
  })

  test('installed is disabled, enabled, removed and kept, each at the next start', async ({
    page,
    service,
  }) => {
    await installed(service, numbers())
    await open(page, service)
    const listed = row(page, NUMBERS)
    await expect(start(listed, 'now')).toHaveText('Loaded', FIRST_LOAD)

    await button(listed, 'Disable Numbers').click()
    await expect(start(listed, 'next')).toHaveText('Leaves it disabled')
    await expect(restartPart(page).locator('[data-reason]')).toHaveText([
      'org.example.numbers is disabled at the next start.',
    ])
    await button(listed, 'Enable Numbers').click()
    await expect(listed.locator('[data-start="next"]')).toHaveCount(0)
    await expect(restartPart(page)).toHaveCount(0)

    await button(listed, 'Remove Numbers').click()
    await expect(start(listed, 'next')).toHaveText('Removes it')
    // Named as it was, whatever the server says of one whose removal is asked.
    await expect(listed.locator('h4')).toHaveText('Numbers')
    await button(listed, 'Keep Numbers').click()
    await expect(listed.locator('[data-start="next"]')).toHaveCount(0)
    expect(await read(service, 'extensions', 'pending')).toEqual([])

    await button(listed, 'Disable Numbers').click()
    await expect(start(listed, 'next')).toHaveText('Leaves it disabled')
    await axe(page)
    await restartedWhereItRuns(service)
    await expect(start(listed, 'now')).toHaveText('Disabled', BACK)
    await expect(listed.locator('[data-start="next"]')).toHaveCount(0)
    await button(listed, 'Enable Numbers').click()
    await expect(start(listed, 'next')).toHaveText('Loads it')
  })

  test('of another version replaces one installed at the next start, which says what its library says', async ({
    page,
    service,
  }) => {
    await installed(service, numbers())
    await open(page, service)
    const listed = row(page, NUMBERS)
    await expect(start(listed, 'now')).toHaveText('Loaded', FIRST_LOAD)

    // The same version from another package is refused, as it is uploaded.
    await upload(
      page,
      await packageFile(service, numbers(), { name: 'numbers-again.tetx', readme: 'Changed.' }),
    )
    const refused = uploadPart(page).locator('.notice')
    await expect(refused).toContainText('The package wasn’t installed')
    await expect(refused).toContainText(
      'org.example.numbers 0.1.0 is installed from another package; give this one another version',
    )
    await expect(refused).not.toHaveAttribute('data-guard')
    await expect(listed.locator('[data-start="next"]')).toHaveCount(0)

    await upload(page, await packageFile(service, numbers('0.2.0')))
    await expect(uploadPart(page).locator('.notice')).toContainText(
      'Numbers 0.2.0 is installed, for the next start.',
    )
    await expect(listed.locator('.version')).toHaveText('0.2.0')
    await expect(start(listed, 'now')).toHaveText('Loaded, version 0.1.0')
    await expect(start(listed, 'next')).toHaveText('Loads it')
    await expect(restartPart(page).locator('[data-reason]')).toHaveText([
      'org.example.numbers 0.2.0 replaces 0.1.0: it loads at the next start.',
    ])
    await axe(page)

    // The fixture's library says it is 0.1.0, whatever its manifest says: its loader refuses
    // it, and the section says why, as it would for a package built wrong.
    await restartedWhereItRuns(service)
    await expect(start(listed, 'now')).toContainText('Refused: ', BACK)
    await expect(start(listed, 'now')).toContainText(
      'says it is `org.example.numbers` 0.1.0, and its manifest says `org.example.numbers` 0.2.0',
    )
    await expect(listed.locator('.version')).toHaveText('0.2.0')
    await expect(restartPart(page)).toHaveCount(0)
  })
})

test('the live view’s node is chosen, refused where the preview says, and cleared', async ({
  page,
  service,
}) => {
  await open(page, service)
  const live = livePart(page)
  const runs = live.locator('[data-live-node]')
  await expect(runs).toHaveText('The live view runs no node.', FIRST_LOAD)
  await expect(live.getByRole('combobox', { name: 'Node', exact: true })).toHaveText(
    'tetera.crop 1.0.0',
  )
  await expect(live.locator('.live-image')).toHaveAttribute('data-status', 'live', FIRST_LOAD)
  const parameters = live.getByRole('group', { name: 'Its parameters', exact: true })
  for (const [name, value] of [
    ['X', '0'],
    ['Y', '0'],
    ['Height', '48'],
  ] as const) {
    await field(parameters, name).fill(value)
    await field(parameters, name).press('Enter')
  }

  // Its width left out: refused, at its width, and the live view runs no node.
  await button(live, 'Use it').click()
  await expect(field(parameters, 'Width')).toHaveAccessibleDescription(/it is missing/)
  await expect(field(parameters, 'Width')).toHaveAttribute('aria-invalid', 'true')
  await expect(runs).toHaveText('The live view runs no node.')
  expect(await read(service, 'preview', 'live_node')).toBeNull()
  await axe(page)

  await field(parameters, 'Width').fill('64')
  await field(parameters, 'Width').press('Enter')
  await button(live, 'Use it').click()
  await expect(runs).toHaveText(
    'The live view runs tetera.crop 1.0.0, by tetera.pipeline: x 0, y 0, width 64, height 48.',
  )
  await expect(field(parameters, 'Width')).not.toHaveAttribute('aria-invalid', 'true')
  expect(await read(service, 'preview', 'live_node')).toEqual({
    node: 'tetera.crop',
    parameters: { x: 0, y: 0, width: 64, height: 48 },
  })
  await expect(live.locator('.live-image')).toHaveAttribute('data-status', 'live')

  await button(live, 'Clear').click()
  await expect(runs).toHaveText('The live view runs no node.')
  await expect(button(live, 'Clear')).toBeDisabled()
  expect(await read(service, 'preview', 'live_node')).toBeNull()
})

test('the restart offered links to the Power tab, which offers it too', async ({
  page,
  service,
}) => {
  await offerTheRestart(page)
  await installed(service, numbers())
  await open(page, service)
  const listed = row(page, NUMBERS)
  await expect(start(listed, 'now')).toHaveText('Loaded', FIRST_LOAD)
  await button(listed, 'Disable Numbers').click()
  const elsewhere = restartPart(page).locator('.elsewhere')
  await expect(elsewhere).toHaveText(
    'Or restart it from the Power tab, which can force it past a hardware job.',
  )
  await elsewhere.getByRole('link', { name: 'Power tab', exact: true }).click()
  await expect(page).toHaveURL(/#\/power$/)
  await expect(page.locator('main').getByRole('heading', { level: 1, name: 'Power' })).toBeVisible()
  await expect(button(page.locator('main'), 'Restart the service…')).toBeEnabled()
})

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in the ${theme} theme`, () => {
    test('the section looks as its baseline, and axe finds nothing', async ({ page, service }) => {
      // Tall enough for the whole section, which the view scrolls.
      await page.setViewportSize({ width: 1280, height: 1600 })
      await installed(service, numbers())
      await open(page, service, theme)
      await expect(start(row(page, NUMBERS), 'now')).toHaveText('Loaded', FIRST_LOAD)
      await expect(livePart(page).locator('[data-live-node]')).toHaveText(
        'The live view runs no node.',
      )
      await expect(livePart(page).locator('.live-image')).toHaveAttribute('data-status', 'live')
      await page.mouse.move(0, 0)
      await expect(view(page)).toHaveScreenshot(`extensions-${theme}.png`, {
        mask: [page.locator('.live-image')],
      })
      await axe(page)
    })

    test('the restart’s confirmation looks as its baseline, and axe finds nothing', async ({
      page,
      service,
    }) => {
      await offerTheRestart(page)
      await installed(service, numbers())
      await open(page, service, theme)
      const listed = row(page, NUMBERS)
      await expect(start(listed, 'now')).toHaveText('Loaded', FIRST_LOAD)
      await button(listed, 'Disable Numbers').click()
      await button(restartPart(page), 'Restart the service…').click()
      const asked = page.getByRole('dialog')
      await expect(asked).toContainText(
        'Power’s dry run is on: nothing is restarted, and it is logged.',
      )
      await page.mouse.move(0, 0)
      await expect(asked).toHaveScreenshot(`restart-the-service-${theme}.png`)
      await axe(page, '[role="dialog"]')
      await button(asked, 'Cancel').click()
      await expect(asked).toBeHidden()
      expect(await read(service, 'extensions', 'pending')).toMatchObject([{ id: NUMBERS }])
      // The notice, with the restart offered and the Power tab linked.
      await axe(page)
    })
  })
}
