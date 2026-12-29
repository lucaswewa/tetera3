// Autofocus on the Control tab (P3.10), against the service: tetera-server with the simulated
// stage, camera and light (e2e/api/service.ts), through the dev server.
//
// `a` focuses from 50 µm out: the stage ends within the depth of field of the simulator's focus,
// as its truth says, the run's progress said as it goes, and where it focused once it has. Its
// button stops it, by keyboard, keeping the focus, and the stage goes back where it started. While
// another job holds the instrument, it is refused, saying which. Each wait is for what the page
// shows, or for what the service says, never for a time: a bound is where a test fails rather
// than hangs.
import type { Page } from '@playwright/test'
import { API_PREFIX, expect, test, type Service } from '../../api/service.js'
import { begin, over, reread } from './seed.js'
import { DEVICES, axis, button, open, part, position, read, streaming, tenths } from './tab.js'

test.use({
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  serviceDevices: DEVICES,
})

/**
 * How long a run of autofocus may take, at most: a bound of failure, not a measure. It sweeps a
 * step for each frame as they come, and the server renders each on the CPU, a second or more on
 * a machine that builds while it tests, as P3.03's kit tests found.
 */
const FOCUSING = { timeout: 600_000 }

/** How long a test that focuses may take, the run and the rest. */
const RUN = 720_000

/** How long a move, or a stop, may take, at most: a bound of failure. */
const MOVING = { timeout: 60_000 }

/**
 * The depth of field of the simulator's 10× NA 0.28 on its 2.4 µm sites, µm: λn / NA² + ne / (M
 * NA), as P3.03's kit test takes it.
 */
const DEPTH_OF_FIELD = 0.55 / (0.28 * 0.28) + 2.4 / (10 * 0.28)

/** How far from where it was asked the stage may stop, µm: the simulated stage's step. */
const STEP = 0.32

/** The stage's z that puts the slide in focus at the frame's middle, as the simulator's truth says. */
async function inFocus(service: Service): Promise<number> {
  const truth = (await read(service, 'simulation', 'camera_truth')) as { in_focus_z: number }
  return truth.in_focus_z
}

/** The stage moved along z to `z`, straight, and the tab showing it there. */
async function focusAt(page: Page, service: Service, z: number) {
  let moved = await begin(service, 'stage', 'move_absolute', { z })
  await expect
    .poll(async () => {
      moved = await reread(service, moved)
      return over(moved.status)
    }, MOVING)
    .toBe(true)
  expect(moved.status, JSON.stringify(moved.error)).toBe('completed')
  await expect(axis(page, 'z')).toHaveText(`z ${tenths(z).replace('-', '\u2212')}`)
}

/** What holds the instrument, as the service says: its lock's holder's title. */
async function holder(service: Service): Promise<string | null> {
  const status = (await read(service, 'status', 'status')) as {
    lock: { holder: { claim: { title: string } } | null }
  }
  return status.lock.holder?.claim.title ?? null
}

/** The titles of the jobs the service says it has. */
async function jobs(service: Service): Promise<string[]> {
  const status = (await read(service, 'status', 'status')) as { jobs: { title: string }[] }
  return status.jobs.map((job) => job.title)
}

const focus = (page: Page) => part(page, 'Focus')
const said = (page: Page) => focus(page).locator('.notice')
const progress = (page: Page) => focus(page).locator('.progress')

test('`a` focuses from 50 µm out, saying how far it has got, and where it focused', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  await open(page, service)
  await streaming(page)
  const out = (await inFocus(service)) + 50
  await focusAt(page, service, out)
  await page.keyboard.press('a')
  await expect(button(focus(page), 'Stop')).toBeVisible()
  await expect(progress(page)).not.toHaveText('')
  await expect(said(page)).toContainText('In focus', FOCUSING)
  await expect(said(page)).toContainText('µm from where it started.')
  await expect(progress(page)).toHaveText('')
  const at = (await position(service)).z
  const off = at - (await inFocus(service))
  expect(
    Math.abs(off),
    `the stage at ${at.toFixed(2)} µm, ${off.toFixed(2)} µm from the focus`,
  ).toBeLessThanOrEqual(DEPTH_OF_FIELD / 2)
  await expect(button(focus(page), 'Autofocus')).toBeEnabled()
})

test('stops as asked, by keyboard, keeping the focus, and the stage goes back where it started', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  await open(page, service)
  await streaming(page)
  const start = (await position(service)).z
  await button(focus(page), 'Autofocus').focus()
  await page.keyboard.press('Enter')
  const stop = button(focus(page), 'Stop')
  await expect(stop).toBeFocused()
  // Under way: the stage has left where it started.
  await expect
    .poll(async () => Math.abs((await position(service)).z - start) > STEP, MOVING)
    .toBe(true)
  await page.keyboard.press('Enter')
  await expect(said(page)).toContainText('Autofocus stopped', MOVING)
  await expect(said(page)).toContainText('The stage goes back to where it started.')
  await expect(button(focus(page), 'Autofocus')).toBeFocused()
  await expect.poll(() => read(service, 'stage', 'state'), MOVING).toBe('idle')
  expect(Math.abs((await position(service)).z - start)).toBeLessThanOrEqual(STEP)
})

test('is refused, saying which job holds the instrument, while one does', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  await open(page, service)
  await streaming(page)
  // The camera–stage mapping holds the instrument for as long as it measures, a minute or more.
  const holding = await begin(service, 'camera_stage_mapping', 'run', { settings: {} })
  await expect.poll(() => holder(service), MOVING).toBe('Camera–stage mapping')
  await page.keyboard.press('a')
  await expect(said(page)).toContainText('The microscope is busy')
  await expect(said(page)).toContainText(
    'Camera–stage mapping holds the instrument: autofocus once it has finished.',
  )
  expect(await jobs(service)).not.toContain('Autofocus')
  await expect(button(focus(page), 'Autofocus')).toBeEnabled()
  // Stopped, it lets the instrument go.
  await fetch(`${service.url}${API_PREFIX}/action_invocations/${holding.id}`, { method: 'DELETE' })
  await expect.poll(() => holder(service), MOVING).toBeNull()
})
