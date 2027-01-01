// Checkpoint B's third step (P2.19): the stage on grblHAL's simulator, with
// configs/grblhal-simulated.toml's devices: the simulated camera, and the stage `grbl` on the
// simulator, started on a port the system picks and named in the device's settings (grbl.ts).
// On the simulator as built, homing off, the stage starts still and healthy: it jogs by the D-pad
// and by the arrow keys, and a long move halts when Stop is pressed, short of its target; by
// pointer, by keyboard alone, and its look in both themes, on Control and in the status's details.
// The step's alarm is apart: the simulator put in alarm before the server connects, by a probe
// that never touches (grbl.ts), the alarm shown on the status indicator, and Unlock the stage
// clearing it where the stage stands, as the simulator can't home: it has no switches (P2.07).
// P2.28 gave the HAL's `home` that, and Control the button.
// Only with TETERA_GRBL_SIM=1, as P2.07's tests on the simulator run, one at a time. Each wait is
// for what the page shows, or for what the service says, never for a time. The status's looks are
// taken with the stylesheet the Power step's is: the live image hidden behind the dialog, and the
// masked time beside its level as wide whatever the date (P4.11's notes; P4.12).
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import type { Locator, Page } from '@playwright/test'
import { asBuilt, inAlarm, simulatorSettings, type Simulator } from './grbl.js'
import {
  CHANGE,
  FIRST_LOAD,
  RUN,
  THEMES,
  USE,
  away,
  axe,
  button,
  deviceLine,
  devicesOf,
  expect,
  fitted,
  indicator,
  inTheme,
  pad,
  part,
  read,
  shown,
  statusDetails,
  tabTo,
  tabs,
  test,
  view,
  type Service,
} from './harness.js'

/**
 * The stylesheet applied while the status dialog's looks are taken, as power.spec.ts and
 * extensions.spec.ts apply it: the live image hidden behind the dialog, whose rounded corners are
 * drawn over its frames, which change (P2.19's notes, "Under load"; P3.15's notes), and the time
 * the status last changed as wide whatever the date, as its mask is as wide as it (P4.11's notes).
 */
const STATUS_LOOK = fileURLToPath(new URL('no-live-image.css', import.meta.url))

/** The step's configuration, and its devices: the stage's kind, and the others. */
const CONFIG = 'grblhal-simulated.toml'
const { stage: KIND = '', ...OTHERS } = devicesOf(CONFIG)

/**
 * How long the stage may take to be still on the simulator: longer than any of the step's motions,
 * the longest 199 mm at 500 mm/min, 24 s.
 */
const MOTION = { timeout: 60_000 }

type Axis = 'x' | 'y' | 'z'

/** Where the service says the stage is, µm. */
async function at(service: Service): Promise<Record<Axis, number>> {
  return (await read(service, 'stage', 'position')) as Record<Axis, number>
}

/** What the stage can do, as far as the step reads it: each axis's travel and speed, µm. */
interface Capabilities {
  axes: { axis: string; travel: { min: number; max: number }; max_speed: number }[]
  resolution: number
}

async function capabilities(service: Service): Promise<Capabilities> {
  return (await read(service, 'stage', 'capabilities')) as Capabilities
}

/*
 * What the status and Control say of the alarm of a stage that can't home, as the simulator can't,
 * and what clears it: P2.28's words. A stage that homes keeps P2.07's: the status's
 * `in alarm: home it to clear it`, and Control's Home the stage.
 */
/** The stage's first reason in the status, at Fault. */
const ALARM = 'in alarm: unlock it to clear it'
/**
 * Control's notice, after the word its tone says, and what it says once the app has read that the
 * stage can't home.
 */
const NOTICE = /^Warning: The stage is in alarm$/
const CANT_HOME =
  'It may have lost its place, and it can’t home: unlock it to move it again from where it stands.'
/** The notice's button, the dialog it asks in and what that says, and the dialog's button. */
const CLEAR = 'Unlock the stage'
const ASKED = 'Unlock the stage?'
const STAYS =
  'It stays where it is, but the position it shows may be off: it can’t home to find its place again.'
const CONFIRM = 'Unlock'
/** The notice Control shows if the stage doesn't unlock. */
const FAILED = 'The stage didn’t unlock'

/** The notice Control shows while the stage is in alarm. */
const alarmNotice = (page: Page) => part(page, 'Stage').getByText(NOTICE)

/**
 * Control's notice as it reads once the app has read the stage's capabilities: until then it takes
 * the stage to home, and offers Home the stage.
 */
async function cantHomeShown(page: Page): Promise<void> {
  const stage = part(page, 'Stage')
  await expect(alarmNotice(page)).toBeVisible(FIRST_LOAD)
  await expect(stage.getByText(CANT_HOME)).toBeVisible(CHANGE)
  await expect(button(stage, CLEAR)).toBeVisible()
}

/** The dialog that asks before the stage is unlocked, open, saying what unlocking leaves. */
async function askedShown(page: Page): Promise<Locator> {
  const asked = page.getByRole('dialog', { name: ASKED })
  await expect(asked).toBeVisible()
  await expect(asked.getByText(STAYS)).toBeVisible()
  return asked
}

/** Where the probe leaves the stage, µm: 5 mm towards minus along y, from 0, 0, 0. */
const PROBED: Record<Axis, number> = { x: 0, y: -5_000, z: 0 }

/** The simulator of the test running, stopped after it, before its folder goes. */
let sim: Simulator | undefined

/** A device's line in what the service says of its status. */
interface DeviceStatus {
  role: string
  kind: string
  level: string
  reasons: string[]
}

/** The stage's line in what the service says of its status. */
async function stageStatus(service: Service): Promise<DeviceStatus | string> {
  const said = (await read(service, 'status', 'status')) as { devices: DeviceStatus[] }
  return said.devices.find((one) => one.role === 'stage') ?? 'no stage'
}

/** The service given the stage on the simulator as built: healthy, as the server connects. */
async function asBuiltOn(service: Service): Promise<void> {
  sim = await asBuilt(join(service.folder, 'simulator'))
  await fitted(service, 'stage', KIND, simulatorSettings(sim))
  await expect
    .poll(() => stageStatus(service), FIRST_LOAD)
    .toMatchObject({ kind: KIND, level: 'healthy' })
}

/**
 * The service given the stage on the simulator, put in alarm before the server connects: the
 * status says so, as the server connects to it, and the stage stands where the probe left it.
 */
async function inAlarmOn(service: Service): Promise<void> {
  sim = await inAlarm(join(service.folder, 'simulator'))
  await fitted(service, 'stage', KIND, simulatorSettings(sim))
  // Its one reason, as the stage found the alarm as it opened, which gives no error. An alarm it
  // sees come would put the driver's error after it, `it failed: hardware: …` (P2.28).
  await expect
    .poll(() => stageStatus(service), FIRST_LOAD)
    .toMatchObject({ kind: KIND, level: 'fault', reasons: [ALARM] })
  await standsAt(service, PROBED)
}

/** The status's details, open: the stage healthy, as the camera is. */
async function healthyShown(details: Locator): Promise<void> {
  const stage = deviceLine(details, 'stage')
  await expect(stage.locator('.kind')).toHaveText(KIND)
  await expect(stage.locator('.level')).toHaveText('Healthy')
  await expect(deviceLine(details, 'camera').locator('.level')).toHaveText('Healthy')
}

/** The status's details, open: the stage in alarm, at Fault, saying why. */
async function alarmShown(details: Locator): Promise<void> {
  const stage = deviceLine(details, 'stage')
  await expect(stage.locator('.kind')).toHaveText(KIND)
  await expect(stage.locator('.level')).toHaveText('Fault')
  // Its one reason, as in the service's status.
  await expect(stage.locator('.reasons li')).toHaveText([ALARM])
}

/**
 * The alarm cleared where the stage stands: healthy, with no reason left, the notice gone, still,
 * and where it was.
 */
async function cleared(page: Page, service: Service): Promise<void> {
  await expect(indicator(page)).toHaveAttribute('data-level', 'healthy', CHANGE)
  await expect
    .poll(() => stageStatus(service), CHANGE)
    .toMatchObject({ kind: KIND, level: 'healthy', reasons: [] })
  await expect(alarmNotice(page)).toBeHidden()
  await expect(page.getByText(FAILED)).toHaveCount(0)
  await still(page, service)
  expect(await read(service, 'stage', 'state')).not.toBe('alarm')
  await standsAt(service, PROBED)
}

/** The stage still, as Control's line and the service say. */
async function still(page: Page, service: Service): Promise<void> {
  await expect(part(page, 'Stage').locator('.doing')).toHaveText('', MOTION)
  await expect.poll(() => read(service, 'stage', 'moving'), CHANGE).toBe(false)
}

/** The stage where `where` says, as the service says, to its resolution, µm. */
async function standsAt(service: Service, where: Record<Axis, number>): Promise<void> {
  const { resolution } = await capabilities(service)
  const now = await at(service)
  for (const axis of ['x', 'y', 'z'] as const) {
    expect(
      Math.abs(now[axis] - where[axis]),
      `${axis} at ${now[axis]} µm, not ${where[axis]}`,
    ).toBeLessThanOrEqual(Math.max(resolution, 0.5))
  }
}

/** Which way along `axis` has room for `um` from where the stage is: 1 or −1. */
async function roomFor(service: Service, axis: Axis, um: number): Promise<1 | -1> {
  const now = (await at(service))[axis]
  const travel = (await capabilities(service)).axes.find((one) => one.axis.toLowerCase() === axis)
  if (travel === undefined) throw new Error(`the stage says no travel for ${axis}`)
  return now + um <= travel.travel.max ? 1 : -1
}

/** The stage moved along `axis` by `um` from `from`, to its resolution, and still. */
async function movedBy(
  page: Page,
  service: Service,
  axis: Axis,
  from: Record<Axis, number>,
  um: number,
): Promise<void> {
  const { resolution } = await capabilities(service)
  await expect
    .poll(async () => Math.abs((await at(service))[axis] - (from[axis] + um)), CHANGE)
    .toBeLessThanOrEqual(Math.max(resolution, 0.5))
  await still(page, service)
}

/** The D-pad's button and the arrow key that move along `axis` the way `sign` says. */
function controls(axis: 'x' | 'y', sign: 1 | -1): { label: string; key: string } {
  if (axis === 'x')
    return sign > 0
      ? { label: 'Move right', key: 'ArrowRight' }
      : { label: 'Move left', key: 'ArrowLeft' }
  return sign > 0 ? { label: 'Move down', key: 'ArrowDown' } : { label: 'Move up', key: 'ArrowUp' }
}

/**
 * A move along x to the far end of its travel, a margin short of it: long enough, at the stage's
 * fastest, to be halted seconds before it ends. Its target, and where it started, µm.
 */
async function longMove(service: Service): Promise<{ from: number; target: number }> {
  const from = (await at(service)).x
  const x = (await capabilities(service)).axes.find((one) => one.axis.toLowerCase() === 'x')
  if (x === undefined) throw new Error('the stage says no travel for x')
  const far =
    from - x.travel.min > x.travel.max - from ? x.travel.min + 1_000 : x.travel.max - 1_000
  const seconds = Math.abs(far - from) / x.max_speed
  expect(seconds, 'a move long enough to halt, seconds before it ends').toBeGreaterThan(5)
  return { from, target: Math.round(far) }
}

/** Halted short of `target`, from `from`, still, and not in alarm. */
async function halted(page: Page, service: Service, from: number, target: number): Promise<void> {
  await still(page, service)
  const x = (await at(service)).x
  expect(Math.abs(x - from), 'it moved').toBeGreaterThan(0)
  expect(Math.abs(target - x), 'it stopped short of its target').toBeGreaterThan(500)
  await expect(indicator(page)).toHaveAttribute('data-level', 'healthy')
  await expect(button(part(page, 'Stage'), 'Move')).toBeVisible()
}

const moveTo = (page: Page, axis: Axis) =>
  page.getByRole('group', { name: 'Move to' }).getByLabel(axis, { exact: true })

test.describe('step 3, the stage on grblHAL’s simulator', () => {
  test.skip(
    process.env.TETERA_GRBL_SIM !== '1',
    'grblHAL’s simulator is started only with TETERA_GRBL_SIM=1, as P2.07’s tests start it',
  )
  test.use({ ...USE, serviceDevices: OTHERS })
  test.afterEach(async () => {
    await sim?.stop()
    sim = undefined
  })

  test('by pointer: healthy as it starts, jogged by the D-pad, and halted', async ({
    page,
    service,
  }) => {
    test.setTimeout(RUN)
    await asBuiltOn(service)

    await test.step('3. The stage on the simulator, healthy on the status indicator', async () => {
      await page.goto('/#/control')
      await shown(page, 'Control', FIRST_LOAD)
      await expect(indicator(page)).toHaveAttribute('data-level', 'healthy', FIRST_LOAD)
      await indicator(page).click()
      await healthyShown(statusDetails(page))
      await axe(page, '[role="dialog"]')
      await button(statusDetails(page), 'Close').click()
      await expect(statusDetails(page)).toBeHidden()
      await axe(page)
    })

    await test.step('3. It jogs by the D-pad, a step for each press', async () => {
      const sign = await roomFor(service, 'x', 100)
      let from = await at(service)
      await button(pad(page), controls('x', sign).label).click()
      await movedBy(page, service, 'x', from, sign * 100)
      const down = await roomFor(service, 'y', 100)
      from = await at(service)
      await button(pad(page), controls('y', down).label).click()
      await movedBy(page, service, 'y', from, down * 100)
    })

    await test.step('3. A long move halts when Stop is pressed, short of its target', async () => {
      const { from, target } = await longMove(service)
      await moveTo(page, 'x').fill(String(target))
      await button(part(page, 'Stage'), 'Move').click()
      const stop = button(part(page, 'Stage'), 'Stop')
      await expect(stop).toBeVisible(CHANGE)
      await expect.poll(async () => (await at(service)).x !== from, CHANGE).toBe(true)
      await stop.click()
      await halted(page, service, from, target)
    })
  })

  test('by keyboard alone: healthy as it starts, jogged by the arrows and the D-pad, and halted', async ({
    page,
    service,
  }) => {
    test.setTimeout(RUN)
    await asBuiltOn(service)

    await test.step('3. The stage on the simulator, healthy on the status indicator', async () => {
      await page.goto('/')
      await shown(page, 'View', FIRST_LOAD)
      await tabs(page, 1)
      await shown(page, 'Control')
      await expect(indicator(page)).toHaveAttribute('data-level', 'healthy', FIRST_LOAD)
      await tabTo(page, indicator(page))
      await page.keyboard.press('Enter')
      await healthyShown(statusDetails(page))
      await page.keyboard.press('Escape')
      await expect(statusDetails(page)).toBeHidden()
      await expect(indicator(page)).toBeFocused()
    })

    await test.step('3. It jogs by the arrow keys and by the D-pad', async () => {
      // Out of the fields, whose keys are their own: the D-pad first, by Tab, then the arrows.
      const sign = await roomFor(service, 'x', 200)
      const { label, key } = controls('x', sign)
      let from = await at(service)
      await tabTo(page, button(pad(page), label))
      await page.keyboard.press('Enter')
      await movedBy(page, service, 'x', from, sign * 100)
      from = await at(service)
      await page.keyboard.press(key)
      await movedBy(page, service, 'x', from, sign * 100)
      const down = await roomFor(service, 'y', 100)
      from = await at(service)
      await page.keyboard.press(controls('y', down).key)
      await movedBy(page, service, 'y', from, down * 100)
    })

    await test.step('3. A long move halts when Stop is pressed, short of its target', async () => {
      const { from, target } = await longMove(service)
      await tabTo(page, moveTo(page, 'x'))
      await page.keyboard.press('Control+A')
      await page.keyboard.type(String(target))
      await tabTo(page, button(part(page, 'Stage'), 'Move'))
      await page.keyboard.press('Enter')
      const stop = button(part(page, 'Stage'), 'Stop')
      await expect(stop).toBeFocused(CHANGE)
      await expect.poll(async () => (await at(service)).x !== from, CHANGE).toBe(true)
      await page.keyboard.press('Enter')
      await halted(page, service, from, target)
    })
  })

  for (const theme of THEMES) {
    test(`the stage looks as its baselines in the ${theme} theme, on Control and in the status`, async ({
      page,
      service,
    }) => {
      await asBuiltOn(service)
      await inTheme(page, theme)
      await page.goto('/#/control')
      await shown(page, 'Control', FIRST_LOAD)
      await expect(indicator(page)).toHaveAttribute('data-level', 'healthy', FIRST_LOAD)
      await away(page)
      await expect(view(page)).toHaveScreenshot(`control-grbl-${theme}.png`, {
        mask: [page.locator('.live-image')],
      })
      await indicator(page).click()
      const details = statusDetails(page)
      await healthyShown(details)
      await away(page)
      await expect(details).toHaveScreenshot(`status-grbl-${theme}.png`, {
        mask: [details.locator('.when')],
        stylePath: STATUS_LOOK,
      })
      await axe(page, '[role="dialog"]')
    })
  }
})

test.describe('step 3, the alarm the simulator raises, and Unlock the stage clearing it where it stands', () => {
  test.skip(
    process.env.TETERA_GRBL_SIM !== '1',
    'grblHAL’s simulator is started only with TETERA_GRBL_SIM=1, as P2.07’s tests start it',
  )
  test.use({ ...USE, serviceDevices: OTHERS })
  test.afterEach(async () => {
    await sim?.stop()
    sim = undefined
  })

  test('by pointer: in alarm as it starts, and cleared where it stands', async ({
    page,
    service,
  }) => {
    test.setTimeout(RUN)
    await inAlarmOn(service)

    await test.step('3. The alarm the simulator raises shows on the status indicator', async () => {
      await page.goto('/#/control')
      await shown(page, 'Control', FIRST_LOAD)
      await expect(indicator(page)).toHaveAttribute('data-level', 'fault', FIRST_LOAD)
      await expect(indicator(page)).toHaveAccessibleName('Status: Fault')
      await indicator(page).click()
      await alarmShown(statusDetails(page))
      await axe(page, '[role="dialog"]')
      await button(statusDetails(page), 'Close').click()
      await expect(statusDetails(page)).toBeHidden()
      await cantHomeShown(page)
      await axe(page)
    })

    await test.step('3. Unlock the stage clears the alarm where the stage stands', async () => {
      await button(part(page, 'Stage'), CLEAR).click()
      const asked = await askedShown(page)
      await axe(page, '[role="dialog"]')
      await button(asked, CONFIRM).click()
      await cleared(page, service)
    })
  })

  test('by keyboard alone: in alarm as it starts, and cleared where it stands', async ({
    page,
    service,
  }) => {
    test.setTimeout(RUN)
    await inAlarmOn(service)

    await test.step('3. The alarm the simulator raises shows on the status indicator', async () => {
      await page.goto('/')
      await shown(page, 'View', FIRST_LOAD)
      await tabs(page, 1)
      await shown(page, 'Control')
      await expect(indicator(page)).toHaveAttribute('data-level', 'fault', FIRST_LOAD)
      await tabTo(page, indicator(page))
      await page.keyboard.press('Enter')
      await alarmShown(statusDetails(page))
      await page.keyboard.press('Escape')
      await expect(statusDetails(page)).toBeHidden()
      await expect(indicator(page)).toBeFocused()
    })

    await test.step('3. Unlock the stage clears the alarm where the stage stands', async () => {
      await cantHomeShown(page)
      await tabTo(page, button(part(page, 'Stage'), CLEAR))
      await page.keyboard.press('Enter')
      const asked = await askedShown(page)
      await tabTo(page, button(asked, CONFIRM))
      await page.keyboard.press('Enter')
      await cleared(page, service)
    })
  })

  for (const theme of THEMES) {
    test(`the alarm looks as its baselines in the ${theme} theme, on Control and in the status`, async ({
      page,
      service,
    }) => {
      await inAlarmOn(service)
      await inTheme(page, theme)
      await page.goto('/#/control')
      await shown(page, 'Control', FIRST_LOAD)
      await cantHomeShown(page)
      await away(page)
      await expect(view(page)).toHaveScreenshot(`control-grbl-alarm-${theme}.png`, {
        mask: [page.locator('.live-image')],
      })
      await indicator(page).click()
      const details = statusDetails(page)
      await alarmShown(details)
      await away(page)
      await expect(details).toHaveScreenshot(`status-grbl-alarm-${theme}.png`, {
        mask: [details.locator('.when')],
        stylePath: STATUS_LOOK,
      })
      await axe(page, '[role="dialog"]')
    })
  }
})
