// The Logging tab in a browser (P1.21), against the service: tetera-server, logging at Info to its
// ring and its file where a test asks, else at Warning to its ring alone, as P1.10's service is
// set up (e2e/api/service.ts). Each invocation of the stage's `set_zero_position` logs a record of
// its own, so a test makes the groups it needs.
//
// The log shows the service's records, newest group first, at the level chosen; follows them as
// the service logs; pages them ten groups at a time, a page read held still; downloads this run's
// file, or says there is none; and reads the new run's log once the service is back. Then its look
// in both themes, over a log held still (still.ts), with axe finding nothing on either page.
import AxeBuilder from '@axe-core/playwright'
import type { Page } from '@playwright/test'
import { readFile, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { API_PREFIX, expect, test, type Service } from '../../api/service.js'
import { STILL, holdStill, type Entry } from './still.js'

type Theme = 'light' | 'dark'

// The times on the groups in the reader's locale and zone: fixed, for the baselines.
test.use({ viewport: { width: 1280, height: 800 }, locale: 'en-GB', timezoneId: 'UTC' })

/** The simulated instrument's devices, as `configs/simulated.toml` names them. */
const SIMULATED = { stage: 'sim-stage', camera: 'sim-camera' }

/** How long a change of the service's may take to reach the page: a bound, never a wait. */
const CHANGE = 20_000

const JSON_TYPE = { 'content-type': 'application/json' }

/** The Logging tab, in `theme`, once its heading is shown. */
async function open(page: Page, theme: Theme = 'light') {
  await page.addInitScript(
    (kept) => localStorage.setItem('tetera.look', kept),
    JSON.stringify({ theme, accent: 'magenta' }),
  )
  await page.goto('/#/logging')
  await expect(page.getByRole('heading', { level: 1, name: 'Logging' })).toBeVisible()
}

/** What axe finds on the page. */
async function axe(page: Page) {
  const results = await new AxeBuilder({ page }).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

const view = (page: Page) => page.locator('main .view')
const showing = (page: Page) => view(page).locator('.showing')
const groups = (page: Page) => view(page).locator('details.group')
const titles = (page: Page) => groups(page).locator('.group-title')
const pageSaid = (page: Page) =>
  view(page).getByRole('navigation', { name: 'Pages' }).locator('.page')
const held = (page: Page) => view(page).locator('[data-held] [role="status"]')

/** Chooses the least level shown. */
async function choose(page: Page, level: string) {
  await view(page).getByRole('combobox', { name: 'Least level' }).click()
  await page.getByRole('option', { name: level, exact: true }).click()
  await expect(view(page).getByRole('combobox', { name: 'Least level' })).toHaveText(level)
}

/** The service logging at Info, to its ring and its file: started again so. */
async function verbose(service: Service) {
  await service.stop()
  const config = join(service.folder, 'tetera.toml')
  const text = await readFile(config, 'utf8')
  const changed = text
    .replace('filter = "warn"', 'filter = "info"')
    .replace('file = false', 'file = true')
  expect(changed).not.toBe(text)
  await writeFile(config, changed)
  await service.restart()
}

/**
 * Has the service set its stage's zero where it is: one record, of its own invocation, logged
 * by the time this returns. The service answers before the action runs, and each invocation
 * waits for the instrument's lock on a thread of its own, so invocations started one after
 * another may run in another order unless each is waited for.
 */
async function zero(service: Service): Promise<string> {
  const answer = await fetch(`${service.url}${API_PREFIX}/stage/set_zero_position`, {
    method: 'POST',
    headers: JSON_TYPE,
    body: 'null',
  })
  expect(answer.status).toBe(201)
  const { id } = (await answer.json()) as { id: string }
  await expect
    .poll(
      async () => {
        const state = await fetch(`${service.url}${API_PREFIX}/action_invocations/${id}`)
        return ((await state.json()) as { status: string }).status
      },
      { timeout: CHANGE },
    )
    .toBe('completed')
  return id
}

/** The service's own records at `level` or above, oldest first, once its search has run. */
async function logged(service: Service, level: string): Promise<Entry[]> {
  const started = await fetch(`${service.url}${API_PREFIX}/logs/search`, {
    method: 'POST',
    headers: JSON_TYPE,
    body: JSON.stringify({ level, limit: 1000 }),
  })
  let record = (await started.json()) as { id: string; status: string; output?: unknown }
  await expect
    .poll(async () => {
      if (record.status === 'pending' || record.status === 'running') {
        const answer = await fetch(`${service.url}${API_PREFIX}/action_invocations/${record.id}`)
        record = (await answer.json()) as typeof record
      }
      return record.status
    })
    .toBe('completed')
  return (record.output as { entries: Entry[] }).entries
}

/** Waits until the page's connection finds the service gone, as P1.10's store has it. */
async function away(page: Page) {
  await expect
    .poll(
      () => page.evaluate("import('/src/api/store.ts').then((m) => m.useConnectionStore().state)"),
      { timeout: CHANGE },
    )
    .not.toBe('connected')
}

/** The records the page holds on this page, by number. */
const seqsShown = (page: Page) =>
  view(page)
    .locator('li.record')
    .evaluateAll((all) =>
      all.map((one) => Number((one as unknown as { dataset: { seq?: string } }).dataset.seq)),
    )

/** "N records", as the page counts them. */
const counted = (n: number) => (n === 1 ? '1 record' : `${n} records`)

test.describe('with the simulated devices, logging at Info', () => {
  test.use({ serviceDevices: SIMULATED })

  test('shows the service’s records, newest group first, each opening to its own', async ({
    page,
    service,
  }) => {
    await verbose(service)
    const ids = [await zero(service), await zero(service), await zero(service)]
    await expect
      .poll(async () => (await logged(service, 'info')).filter((e) => e.invocation).length)
      .toBe(3)
    const records = await logged(service, 'info')
    await open(page)
    await expect(showing(page)).toHaveText(`${counted(records.length)} at Info or above`)
    // Each invocation is a group of its own, the newest first, named by its Thing and action.
    await expect(groups(page).first()).toHaveAttribute('data-key', ids[2] ?? '')
    await expect(groups(page).nth(1)).toHaveAttribute('data-key', ids[1] ?? '')
    await expect(groups(page).nth(2)).toHaveAttribute('data-key', ids[0] ?? '')
    await expect(titles(page).first()).toHaveText('stage.set_zero_position')
    // What the page shows is what the service logged.
    const theirs = new Set(records.map((e) => e.seq))
    expect((await seqsShown(page)).every((seq) => theirs.has(seq))).toBe(true)
    const newest = records.find((e) => e.invocation === ids[2])
    const first = groups(page).first()
    await first.locator('summary').click()
    await expect(first.locator('.record .message')).toHaveText([newest?.message ?? ''])
    await expect(first.locator('.record .target')).toHaveText([newest?.target ?? ''])
    await expect(first.locator('.record time')).toHaveAttribute('datetime', newest?.time ?? '')
    await view(page).getByRole('button', { name: 'Collapse all' }).click()
    await expect(first).not.toHaveAttribute('open')
  })

  test('shows only the records at the level chosen, or says there are none', async ({
    page,
    service,
  }) => {
    await verbose(service)
    await zero(service)
    await open(page)
    const info = await logged(service, 'info')
    await expect(showing(page)).toHaveText(`${counted(info.length)} at Info or above`)
    const warnings = await logged(service, 'warn')
    expect(warnings.length).toBeGreaterThan(0)
    await choose(page, 'Warning')
    await expect(showing(page)).toHaveText(`${counted(warnings.length)} at Warning or above`)
    expect((await seqsShown(page)).sort((a, b) => a - b)).toEqual(warnings.map((e) => e.seq))
    const errors = await logged(service, 'error')
    await choose(page, 'Error')
    if (errors.length === 0) {
      await expect(view(page).locator('[data-nothing]')).toHaveText(
        'Nothing at Error or above. Choose a lower level to see more.',
      )
    } else {
      await expect(showing(page)).toHaveText(`${counted(errors.length)} at Error or above`)
    }
    await choose(page, 'Info')
    await expect(showing(page)).toHaveText(`${counted(info.length)} at Info or above`)
  })

  test('follows the service’s records as it logs them', async ({ page, service }) => {
    await verbose(service)
    await open(page)
    const before = await logged(service, 'info')
    await expect(showing(page)).toHaveText(`${counted(before.length)} at Info or above`)
    const id = await zero(service)
    await expect(groups(page).first()).toHaveAttribute('data-key', id, { timeout: CHANGE })
    await expect(showing(page)).toHaveText(`${counted(before.length + 1)} at Info or above`)
  })

  test('pages ten groups at a time, and holds a page still while it is read', async ({
    page,
    service,
  }) => {
    await verbose(service)
    for (let i = 0; i < 12; i++) await zero(service)
    await open(page)
    await expect(groups(page)).toHaveCount(10)
    await expect(pageSaid(page)).toHaveText(/^Page 1 of [2-9]$/)
    await view(page).getByRole('button', { name: 'Older' }).click()
    await expect(pageSaid(page)).toHaveText(/^Page 2 of [2-9]$/)
    await expect(held(page)).toHaveText('Held at this page: nothing newer yet.')
    const kept = await groups(page).first().getAttribute('data-key')
    const id = await zero(service)
    await expect(held(page)).toHaveText('Held at this page: 1 newer record.', { timeout: CHANGE })
    await expect(groups(page).first()).toHaveAttribute('data-key', kept ?? '')
    await view(page).getByRole('button', { name: 'Show the newest' }).click()
    await expect(pageSaid(page)).toHaveText(/^Page 1 of [2-9]$/)
    await expect(groups(page).first()).toHaveAttribute('data-key', id)
    await expect(view(page).locator('[data-held]')).toHaveCount(0)
  })

  test('downloads this run’s log file', async ({ page, service }) => {
    await verbose(service)
    await open(page)
    const file = view(page).locator('[data-run="this"]')
    await expect(file.locator('.file-said')).toHaveText(/^\d+(\.\d)? (bytes|KB|MB), changed /)
    const link = file.getByRole('link', { name: 'This run’s log' })
    const downloaded = page.waitForEvent('download')
    await link.click()
    const download = await downloaded
    expect(download.suggestedFilename()).toBe('tetera-server.log')
    const text = await readFile(await download.path(), 'utf8')
    const first = (await logged(service, 'info'))[0]
    expect(text).toContain(first?.message ?? 'a record')
  })

  test('reads the new run’s log once the service is back', async ({ page, service }) => {
    await verbose(service)
    const id = await zero(service)
    await open(page)
    await expect(groups(page).first()).toHaveAttribute('data-key', id)
    await service.stop()
    await away(page)
    await service.restart()
    // The new run's ring holds nothing of the last run's invocation.
    await expect(view(page).locator(`details.group[data-key="${id}"]`)).toHaveCount(0, {
      timeout: CHANGE,
    })
    const records = await logged(service, 'info')
    await expect(showing(page)).toHaveText(`${counted(records.length)} at Info or above`)
  })
})

test('says the service keeps no log file, and shows what it logs at Warning', async ({
  page,
  service,
}) => {
  await open(page)
  await expect(view(page).locator('[data-no-files]')).toHaveText(
    'The server keeps no log file: it logs to this list alone.',
  )
  const records = await logged(service, 'info')
  expect(records.length).toBeGreaterThan(0)
  await expect(showing(page)).toHaveText(`${counted(records.length)} at Info or above`)
  await axe(page)
})

for (const theme of ['light', 'dark'] as const) {
  test.describe(`in ${theme}`, () => {
    test('the log looks as its baselines, and axe finds nothing', async ({ page, service }) => {
      expect(service.running).toBe(true)
      await holdStill(page)
      await open(page, theme)
      const shown = STILL.filter((e) => ['info', 'warn', 'error'].includes(e.level))
      await expect(showing(page)).toHaveText(`${shown.length} records at Info or above`)
      await expect(groups(page)).toHaveCount(10)
      await expect(pageSaid(page)).toHaveText('Page 1 of 2')
      const capture = groups(page).filter({ hasText: 'capture.capture' })
      await capture.locator('summary').click()
      await expect(capture.locator('.record')).toHaveCount(3)
      await page.evaluate('document.activeElement?.blur()')
      await page.mouse.move(1279, 799)
      await expect(view(page)).toHaveScreenshot(`log-${theme}.png`)
      await axe(page)

      await view(page).getByRole('button', { name: 'Older' }).click()
      await expect(pageSaid(page)).toHaveText('Page 2 of 2')
      await expect(held(page)).toHaveText('Held at this page: nothing newer yet.')
      await page.evaluate('document.activeElement?.blur()')
      await page.mouse.move(1279, 799)
      await expect(view(page)).toHaveScreenshot(`older-${theme}.png`)
      await axe(page)
    })
  })
}
