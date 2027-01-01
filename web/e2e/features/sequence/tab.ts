// The Sequence tab's end-to-end tests' ways with the page and the service (P4.08): the tab opened
// in a theme, its parts, facts and fields found by their names, and a run of the `sequence`
// workflow begun straight, as a script would. Each wait is for what the page shows, or for what
// the service says, never for a time.
import type { Locator, Page } from '@playwright/test'
import { API_PREFIX, expect, type Service } from '../../api/service.js'
import { FIRST_LOAD, type Theme } from '../control/tab.js'

export { DEVICES, FIRST_LOAD, NO_LIVE_IMAGE, axe, type Theme } from '../control/tab.js'

/** The tab, in `theme`, against `service`, once its form is drawn and Start may be pressed. */
export async function open(page: Page, service: Service, theme: Theme = 'light') {
  expect(service.running).toBe(true)
  await page.addInitScript(
    (kept) => localStorage.setItem('tetera.look', kept),
    JSON.stringify({ theme, accent: 'magenta' }),
  )
  await page.goto('/#/sequence')
  await expect(page.getByRole('heading', { level: 1, name: 'Sequence' })).toBeAttached(FIRST_LOAD)
  await expect(start(page)).toBeEnabled(FIRST_LOAD)
  await expect(plan(page)).not.toHaveText('')
}

export const view = (page: Page) => page.locator('main .view')
/** The pane's part whose heading is `name`: New sequence, Running, or Sequence ended. */
export const part = (page: Page, name: string) =>
  page.locator('.pane').getByRole('region', { name, exact: true })
export const start = (page: Page) =>
  page.getByRole('button', { name: 'Start the sequence', exact: true })
export const plan = (page: Page) => page.locator('[data-plan]')
/** What the fact `name` of the part shown says: name, taken, skipped, ran or left. */
export const fact = (page: Page, name: string) => page.locator(`.pane [data-fact="${name}"]`)
/** What the run does now, as the line under its progress says it. */
export const doing = (page: Page) => part(page, 'Running').locator('.doing')
/** What is said in the pane: beside the form, or at the run's end. */
export const said = (page: Page) => page.locator('.pane .notice')
export const log = (page: Page) => page.getByRole('log', { name: 'The sequence’s log' })
export const latest = (page: Page) => page.locator('.latest')
export const button = (within: Page | Locator, name: string) =>
  within.getByRole('button', { name, exact: true })
export const link = (within: Page | Locator, name: string) =>
  within.getByRole('link', { name, exact: true })

/** The form's field labelled `label`: Interval, Autofocus range or Name. */
export const field = (page: Page, label: string) =>
  part(page, 'New sequence').getByLabel(label, { exact: true })
/** A part of the duration: Hours, Minutes or Seconds. */
export const duration = (page: Page, name: 'Hours' | 'Minutes' | 'Seconds') =>
  page.getByRole('group', { name: 'Duration' }).getByRole('spinbutton', { name, exact: true })
export const autofocus = (page: Page) =>
  page.getByRole('switch', { name: 'Autofocus before each frame', exact: true })

/** `value` entered in `input` and committed, as a reader does with Enter. */
export async function enter(input: Locator, value: string) {
  await input.fill(value)
  await input.press('Enter')
}

/** The sequence set as `settings` are, in the tab's form. */
export async function set(
  page: Page,
  settings: {
    interval?: string
    seconds?: string
    minutes?: string
    /** Autofocus before each frame, over its range as the form has it. */
    autofocus?: true
    name?: string
  },
) {
  if (settings.interval !== undefined) await enter(field(page, 'Interval'), settings.interval)
  if (settings.minutes !== undefined) await enter(duration(page, 'Minutes'), settings.minutes)
  if (settings.seconds !== undefined) await enter(duration(page, 'Seconds'), settings.seconds)
  if (settings.autofocus === true) {
    await autofocus(page).click()
    await expect(autofocus(page)).toBeChecked()
  }
  if (settings.name !== undefined) await field(page, 'Name').fill(settings.name)
}

/** The ID of the dataset the ended run's Gallery link names. */
export async function datasetOf(page: Page): Promise<string> {
  const href = await link(part(page, 'Sequence ended'), 'Open it in the Gallery').getAttribute(
    'href',
  )
  const id = /^#\/gallery\/([0-9a-f-]{36})$/.exec(href ?? '')?.[1]
  expect(id, `the Gallery's link, ${href}`).toBeDefined()
  return id!
}

/** An invocation's record, as far as these tests read it. */
export interface Invocation {
  readonly id: string
  readonly status: string
  readonly output?: unknown
  readonly error?: unknown
}

/** A run of the sequence begun straight, with `settings` for it alone, as a script would. */
export async function begin(service: Service, settings: Record<string, unknown>) {
  const started = await fetch(`${service.url}${API_PREFIX}/sequence/run`, {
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

/** The jobs the service's status lists, as it says them. */
export async function jobs(service: Service): Promise<{ kind: string; state: string }[]> {
  const answer = await fetch(`${service.url}${API_PREFIX}/status/status`)
  return ((await answer.json()) as { jobs: { kind: string; state: string }[] }).jobs
}
