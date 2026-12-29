// The Control tab's end-to-end tests' ways with the page and the service (P1.26, P3.10): the tab
// opened in a theme, its parts and controls found by their names, axe, the stage's position as
// the tab shows it and as the service says it, and the live image's frames. Each wait is for what
// the page shows, or for what the service says, never for a time.
import { fileURLToPath } from 'node:url'
import AxeBuilder from '@axe-core/playwright'
import type { Locator, Page } from '@playwright/test'
import { API_PREFIX, expect, type Service } from '../../api/service.js'

/** A theme of the app's. */
export type Theme = 'light' | 'dark'
/** An axis of the stage's. */
export type Axis = 'x' | 'y' | 'z'
/** The stage's axes. */
export const AXES = ['x', 'y', 'z'] as const

/** The simulated instrument with its light (P3.13), as these tests' services start. */
export const DEVICES = { stage: 'sim-stage', camera: 'sim-camera', illumination: 'sim-light' }

/**
 * The first wait after the page opens: the dev server may be transforming the tab's modules for
 * the first time, and the service starting its devices, so it is never the tightest.
 */
export const FIRST_LOAD = { timeout: 30_000 }

/**
 * The Control tab, in `theme`, against `service`, once it shows where the stage is: at the origin,
 * as it starts.
 */
export async function open(page: Page, service: Service, theme: Theme = 'light') {
  expect(service.running).toBe(true)
  await page.addInitScript(
    (kept) => localStorage.setItem('tetera.look', kept),
    JSON.stringify({ theme, accent: 'magenta' }),
  )
  await page.goto('/#/control')
  await expect(axis(page, 'x')).toHaveText('x 0.0', FIRST_LOAD)
  await expect(axis(page, 'y')).toHaveText('y 0.0')
  await expect(axis(page, 'z')).toHaveText('z 0.0')
}

/**
 * The stylesheet applied while a screenshot is taken of what lies over the live image, a dialog
 * or a notice: the image hidden, as its frames change from one moment to the next.
 */
export const NO_LIVE_IMAGE = fileURLToPath(new URL('no-live-image.css', import.meta.url))

/** What axe finds on the page, or only in `within`, for what hides the rest, as a dialog does. */
export async function axe(page: Page, within?: string) {
  const builder = new AxeBuilder({ page })
  const results = await (within === undefined ? builder : builder.include(within)).analyze()
  expect(
    results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(', ')}`),
  ).toEqual([])
}

export const view = (page: Page) => page.locator('main .view')
export const part = (page: Page, name: string) => page.getByRole('region', { name, exact: true })
export const axis = (page: Page, name: Axis) => page.locator(`.where [data-axis="${name}"]`)
export const doing = (page: Page) => part(page, 'Stage').locator('.doing')
export const button = (within: Page | Locator, name: string) =>
  within.getByRole('button', { name, exact: true })
export const moveTo = (page: Page, name: Axis) =>
  page.getByRole('group', { name: 'Move to' }).getByLabel(name, { exact: true })

/** Where the line says the stage is along `name`, µm. */
export async function shownAt(page: Page, name: Axis): Promise<number> {
  const text = (await axis(page, name).textContent()) ?? ''
  return Number(text.replace(name, '').replace('\u2212', '-').trim())
}

/** What the service says of `property` of `thing`, asked straight. */
export async function read(service: Service, thing: string, property: string): Promise<unknown> {
  const answer = await fetch(`${service.url}${API_PREFIX}/${thing}/${property}`)
  return answer.json()
}

/** Where the service says the stage is, µm. */
export async function position(service: Service): Promise<Record<Axis, number>> {
  return (await read(service, 'stage', 'position')) as Record<Axis, number>
}

/** Puts the stage in alarm, as a hard limit does, by the simulation's fault. */
export async function hardLimit(service: Service) {
  const started = await fetch(`${service.url}${API_PREFIX}/simulation/inject`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ fault: 'stage_hard_limit' }),
  })
  expect(started.status, await started.clone().text()).toBe(201)
}

/** `um` as the line shows it, with a hyphen for a minus: to a tenth, and never −0.0. */
export const tenths = (um: number) => um.toFixed(1).replace(/^-(0\.0)$/, '$1')

/**
 * The stage still, as the line and the service say, and the line showing where the service says
 * it is. The line says it is moving while a jog is on its way, a stop too, as the stage is still
 * for a moment while a jog halts the one before it (P1.26's notes, "After the stage's test saw a
 * jog after its stop").
 */
export async function stopped(page: Page, service: Service, bound = {}) {
  await expect(doing(page)).toHaveText('', bound)
  await expect
    .poll(async () => {
      const state = await read(service, 'stage', 'state')
      if (state !== 'idle') return `the stage ${String(state)}`
      const at = await position(service)
      const said = AXES.map((name) => tenths(at[name])).join(' ')
      const shown = (await Promise.all(AXES.map((name) => shownAt(page, name)))).map(tenths)
      return shown.join(' ') === said ? 'where it is' : `${shown.join(' ')}, not ${said}`
    }, bound)
    .toBe('where it is')
}

/** The live image. */
export const liveImage = (page: Page) => page.locator('.control-tab .live-image')

/** The live image showing the camera's frames. */
export async function streaming(page: Page, bound = FIRST_LOAD) {
  await expect(liveImage(page)).toHaveAttribute('data-status', 'live', bound)
  await expect(liveImage(page).locator('canvas')).toHaveAttribute('data-frames', /^[1-9]/)
}
