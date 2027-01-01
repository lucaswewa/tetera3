// The Slide Scan tab's end-to-end tests' ways with the page and the service (P4.07): the tab
// opened in a theme, a scan workflow kept chosen or chosen by pointer or by keyboard, its parts,
// facts and fields found by their names; and a scan begun straight, as a script would, with what
// the service says of it asked straight: its invocation, the jobs and the lock its status lists,
// and where the stage is. Each wait is for what the page shows, or for what the service says,
// never for a time.
import type { Locator, Page } from '@playwright/test'
import { API_PREFIX, expect, type Service } from '../../api/service.js'
import { FIRST_LOAD, type Theme } from '../control/tab.js'

export { DEVICES, FIRST_LOAD, NO_LIVE_IMAGE, axe, position, type Theme } from '../control/tab.js'

/** Where the tab keeps the scan chosen, and whether the mosaic's tiles are outlined. */
const PREFERENCES = 'tetera.slide-scan'

/**
 * The tab, in `theme`, against `service`, `workflow` chosen as if kept from a visit before (the
 * histo scan, where none is), once its form is drawn and its Start, `label`, may be pressed.
 */
export async function open(
  page: Page,
  service: Service,
  { theme = 'light', workflow, label = 'Start the scan' }: Opening = {},
) {
  expect(service.running).toBe(true)
  await page.addInitScript(
    ([look, key, preferences]) => {
      localStorage.setItem('tetera.look', look)
      if (preferences !== null) localStorage.setItem(key, preferences)
    },
    [
      JSON.stringify({ theme, accent: 'magenta' }),
      PREFERENCES,
      workflow === undefined ? null : JSON.stringify({ workflow, outlines: true }),
    ] as const,
  )
  await page.goto('/#/slide-scan')
  await expect(page.getByRole('heading', { level: 1, name: 'Slide Scan' })).toBeAttached(FIRST_LOAD)
  await expect(start(page, label)).toBeEnabled(FIRST_LOAD)
}

/** How the tab is opened: its theme, the workflow kept chosen, and its Start's words. */
export interface Opening {
  readonly theme?: Theme
  readonly workflow?: string
  readonly label?: string
}

export const view = (page: Page) => page.locator('main .view')
/** The pane's part whose heading is `name`: New scan, Scanning, or Scan ended. */
export const part = (page: Page, name: string) =>
  page.locator('.pane').getByRole('region', { name, exact: true })
export const start = (page: Page, label = 'Start the scan') =>
  page.getByRole('button', { name: label, exact: true })
/** The choice of scan workflow. */
export const workflow = (page: Page) =>
  page.getByRole('combobox', { name: 'Scan workflow', exact: true })
/** What the fact `name` of the part shown says: workflow, name, taken, sites or ran. */
export const fact = (page: Page, name: string) => page.locator(`.pane [data-fact="${name}"]`)
/** What the scan does now, as the line under its progress says it. */
export const doing = (page: Page) => part(page, 'Scanning').locator('.doing')
/** What is said in the pane: beside the form, or at the scan's end. */
export const said = (page: Page) => page.locator('.pane .notice')
export const log = (page: Page) => page.getByRole('log', { name: 'The scan’s log' })
/** The live stitching preview, once the scan's mosaic has a frame. */
export const mosaic = (page: Page) => page.locator('.slide-scan-tab .mosaic')
export const liveImage = (page: Page) => page.locator('.slide-scan-tab .live-image')
export const button = (within: Page | Locator, name: string) =>
  within.getByRole('button', { name, exact: true })
export const link = (within: Page | Locator, name: string) =>
  within.getByRole('link', { name, exact: true })

/** The form's field labelled `label`, as the workflow's panel names it. */
export const field = (page: Page, label: string) =>
  part(page, 'New scan').getByLabel(label, { exact: true })

/** `value` entered in `input` and committed, as a reader does with Enter. */
export async function enter(input: Locator, value: string) {
  await input.fill(value)
  await input.press('Enter')
}

/** The names the choice of workflow offers, its list opened by pointer and shut again. */
export async function offered(page: Page): Promise<string[]> {
  await workflow(page).click()
  const list = page.getByRole('listbox')
  await expect(list).toBeVisible()
  const names = (await list.getByRole('option').allTextContents()).map((one) =>
    one.replace(/\s+/g, ' ').trim(),
  )
  await page.keyboard.press('Escape')
  await expect(list).toBeHidden()
  return names
}

/** The workflow `name` chosen by pointer. */
export async function choose(page: Page, name: string) {
  await workflow(page).click()
  await page.getByRole('listbox').getByRole('option', { name, exact: true }).click()
  await expect(page.getByRole('listbox')).toBeHidden()
  await expect(workflow(page)).toHaveText(name)
}

/**
 * The workflow `name` chosen by keyboard, the choice focused: its list opened with Enter, the
 * arrows down or up as far as `name` lies from the option it opens on, then Enter.
 */
export async function chooseByKeyboard(page: Page, name: string) {
  await expect(workflow(page)).toBeFocused()
  await page.keyboard.press('Enter')
  const list = page.getByRole('listbox')
  await expect(list).toBeVisible()
  const options = list.getByRole('option')
  const names = (await options.allTextContents()).map((one) => one.replace(/\s+/g, ' ').trim())
  const wanted = names.indexOf(name)
  expect(wanted, `${name} in ${names.join(', ')}`).toBeGreaterThanOrEqual(0)
  const highlighted = async () => {
    const all = await options.evaluateAll((each) =>
      each.map((one) => one.getAttribute('data-highlighted') !== null),
    )
    return all.length === names.length && all.filter(Boolean).length === 1
      ? all.indexOf(true)
      : undefined
  }
  await expect.poll(highlighted).toBeDefined()
  for (let moved = 0; moved < names.length; moved += 1) {
    const now = (await highlighted()) ?? wanted
    if (now === wanted) break
    await page.keyboard.press(now < wanted ? 'ArrowDown' : 'ArrowUp')
    await expect.poll(highlighted).not.toBe(now)
  }
  await expect(options.nth(wanted)).toHaveAttribute('data-highlighted')
  await page.keyboard.press('Enter')
  await expect(list).toBeHidden()
  await expect(workflow(page)).toHaveText(name)
}

/** The dataset the ended scan's link `name` opens in the Gallery. */
export async function datasetOf(
  page: Page,
  name = 'Open the scan in the Gallery',
): Promise<string> {
  const href = await link(part(page, 'Scan ended'), name).getAttribute('href')
  const id = /^#\/gallery\/([0-9a-f-]{36})$/.exec(href ?? '')?.[1]
  expect(id, `the link ${name}: ${href}`).toBeDefined()
  return id!
}

/** An invocation's record, as far as these tests read it. */
export interface Invocation {
  readonly id: string
  readonly status: string
  readonly output?: unknown
  readonly error?: unknown
}

/** A run of scan `id` begun straight, with `settings` for it alone, as a script would. */
export async function begin(service: Service, id: string, settings: Record<string, unknown>) {
  const started = await fetch(`${service.url}${API_PREFIX}/${id}/run`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ settings }),
  })
  expect(started.status, await started.clone().text()).toBe(201)
  return (await started.json()) as Invocation
}

/** `record` read again, as its invocation stands now. */
export async function reread(service: Service, record: Invocation): Promise<Invocation> {
  const answer = await fetch(`${service.url}${API_PREFIX}/action_invocations/${record.id}`)
  return (await answer.json()) as Invocation
}

/** The service's status, as far as these tests read it: its jobs and its lock's holder. */
interface Status {
  readonly jobs: readonly { readonly kind: string; readonly state: string }[]
  readonly lock: { readonly holder: unknown }
}

/** The service's status, asked straight. */
export async function status(service: Service): Promise<Status> {
  const answer = await fetch(`${service.url}${API_PREFIX}/status/status`)
  return (await answer.json()) as Status
}

/**
 * The instrument free, as the status says: no job running and none holding its lock. A job's
 * invocation ends as its job finishes, a moment before the job lets the lock go, and a scan
 * started in that moment would be refused, as the tab refuses one while another holds it.
 */
export async function free(service: Service, bound = { timeout: 30_000 }) {
  await expect
    .poll(async () => {
      const now = await status(service)
      return now.jobs.length === 0 && now.lock.holder === null
    }, bound)
    .toBe(true)
}
