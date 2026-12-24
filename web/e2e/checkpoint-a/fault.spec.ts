// The Fault level end to end (P1.30), against the server on the simulated stage and camera: the
// simulation's panel puts the stage in alarm with a hard limit, `simulation`'s `inject`
// `{"fault":"stage_hard_limit"}`, and the status indicator shows Fault, as the service says it,
// with its reason in the details. Clearing the simulation's faults moves nothing and leaves the
// alarm, as the page sees once it has read the status afresh. Homing the stage from Control, the
// `stage` Thing's `home`, ends it: Healthy again, at home. The levels' own looks are P1.21's.
import type { Page } from '@playwright/test'
import {
  API_PREFIX,
  CHANGE,
  FIRST_LOAD,
  SIMULATED,
  atOrigin,
  axis,
  button,
  ended,
  expect,
  indicator,
  part,
  stageAt,
  statusOf,
  stopped,
  tabLink,
  test,
  type Invocation,
} from './checkpoint.js'
import { USE, controlShown, pad, section, sectionLink } from './steps.js'

test.use({ ...USE, serviceDevices: SIMULATED })

const details = (page: Page) => page.getByRole('dialog', { name: 'The microscope’s status' })

/** Whether a response is the service's answer to `method` at `path`, under the API's prefix. */
const answers =
  (method: string, path: string) => (answer: { url(): string; request(): { method(): string } }) =>
    answer.request().method() === method &&
    new URL(answer.url()).pathname === `${API_PREFIX}/${path}`

/**
 * Once the page has read the instrument's status afresh: it reads it one read at a time, each a
 * second after the last ends, so the second read to end from now began after now.
 */
async function readAfresh(page: Page) {
  for (let reads = 0; reads < 2; reads += 1) {
    await page.waitForResponse(answers('GET', 'status/status'), CHANGE)
  }
}

test('a hard limit is a Fault until the stage is homed, and clearing the faults moves nothing', async ({
  page,
  service,
}) => {
  await page.goto('/#/control')
  await controlShown(page)
  await expect(indicator(page)).toHaveAttribute('data-level', 'healthy', FIRST_LOAD)
  // Off its home first, so that homing is seen to move it, and clearing not to.
  await button(pad(page), 'Move right').click()
  await expect(axis(page, 'x')).toHaveText('x 100.0', CHANGE)
  await stopped(page, service)

  await test.step('The simulation’s hard limit: the indicator shows Fault, and why', async () => {
    await tabLink(page, 'Settings').click()
    await sectionLink(page, 'Simulation').click()
    await button(section(page), 'Hit a hard limit').click()
    await expect(indicator(page)).toHaveAttribute('data-level', 'fault', CHANGE)
    await expect(indicator(page)).toHaveAccessibleName('Status: Fault')
    const said = await statusOf(service)
    expect(said.level).toBe('fault')
    const stage = said.devices.find((one) => one.role === 'stage')
    expect(stage?.level).toBe('fault')
    expect(stage?.reasons.length).toBeGreaterThan(0)
    await indicator(page).click()
    const shown = details(page).locator('[data-role="stage"]')
    await expect(shown.locator('.level')).toHaveText('Fault')
    await expect(shown.locator('.reasons li')).toHaveText(stage?.reasons ?? [])
    await expect(details(page).locator('[data-role="camera"] .level')).toHaveText('Healthy')
    await details(page).getByRole('button', { name: 'Close' }).click()
    await expect(details(page)).toBeHidden()
    await expect(indicator(page)).toBeFocused()
  })

  await test.step('Clearing the faults leaves the stage in alarm, where it was', async () => {
    const clearing = page.waitForResponse(answers('POST', 'simulation/clear'))
    await button(section(page), 'Clear the faults').click()
    await ended(service, (await (await clearing).json()) as Invocation)
    await readAfresh(page)
    await expect(indicator(page)).toHaveAttribute('data-level', 'fault')
    expect((await statusOf(service)).level).toBe('fault')
    expect(await stageAt(service)).toBe('(100.0, 0.0, 0.0)')
  })

  await test.step('Homed from Control, the stage is Healthy again, at home', async () => {
    await tabLink(page, 'Control').click()
    // Its notice's title, after the word its tone says to a screen reader.
    const alarm = part(page, 'Stage').getByText(/^Warning: The stage is in alarm$/)
    await expect(alarm).toBeVisible(CHANGE)
    await button(part(page, 'Stage'), 'Home the stage').click()
    const asked = page.getByRole('dialog', { name: 'Home the stage?' })
    await button(asked, 'Home').click()
    await expect(indicator(page)).toHaveAttribute('data-level', 'healthy', CHANGE)
    await expect(alarm).toBeHidden(CHANGE)
    await stopped(page, service)
    await atOrigin(page)
    expect(await stageAt(service)).toBe('(0.0, 0.0, 0.0)')
    expect((await statusOf(service)).level).toBe('healthy')
  })
})
