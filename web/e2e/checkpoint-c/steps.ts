// Checkpoint C's steps 1 to 4 (P3.11), the steps at the top of docs/phases/m3.md, as one person
// takes them from tab to tab, written once for both runs: `Hands` says whether they are done by
// pointer or by keyboard alone (harness.ts). Where the two can't be done alike, each step says
// what the keyboard does instead: a double-click has no key, so the keyboard brings the point
// to the middle by Move to, by the mapping's own arithmetic; and the stacks, which the app has no
// control for, run from Swagger UI's page by pointer and from their Things by a request by
// keyboard, as Checkpoint A ran its spiral scan. What each step found is judged against the
// simulator's truths. Each wait is for what the page shows, or for what the service says, never
// for a time.
import type { Locator, Page } from '@playwright/test'
import { API_PREFIX, expect, type Service } from '../api/service.js'
import { shown } from '../checkpoint-a/checkpoint.js'
import { capturedName, field } from '../checkpoint-a/steps.js'
import { begun } from '../checkpoint-b/harness.js'
import {
  A_RUN,
  CHANGE,
  axe,
  DEPTH_OF_FIELD,
  FIRST_LOAD,
  MOVING,
  LOOKS,
  STACKS,
  TASKS,
  axisOf,
  button,
  cameraTruth,
  castOf,
  evenAndWhite,
  goTo,
  inImage,
  invoke,
  inSection,
  labelled,
  noted,
  outOfFields,
  ranWell,
  landed,
  nextFrame,
  position,
  read,
  record,
  region,
  runDocs,
  said,
  section,
  still,
  tabTo,
  truths,
  wizard,
  type Hands,
  type Matrix,
  type Point,
  type Position,
  type Theme,
} from './harness.js'

/** Asks `label`'s question in `within`, and answers it yes in the dialog named for it. */
export async function asked(
  page: Page,
  hands: Hands,
  within: Locator,
  label: string,
): Promise<Locator> {
  await hands.press(page, button(within, label))
  const dialog = page.getByRole('dialog', { name: label, exact: true })
  await expect(dialog).toBeVisible()
  await hands.press(page, button(dialog, label))
  return dialog
}

/** What lies on the simulated slide, chosen in Settings › Simulation, as a person chooses it. */
async function slide(page: Page, service: Service, hands: Hands, kind: string, value: string) {
  await goTo(page, hands, 'Settings')
  await inSection(page, hands, 'Simulation')
  const sample = section(page).getByRole('combobox', { name: 'Sample', exact: true })
  await hands.choose(page, sample, kind)
  await expect.poll(() => read(service, 'simulation', 'sample_type'), CHANGE).toBe(value)
}

/** The slide taken off the stage, or put back, in Settings › Simulation. */
async function onStage(page: Page, service: Service, hands: Hands, loaded: boolean) {
  await goTo(page, hands, 'Settings')
  await inSection(page, hands, 'Simulation')
  await hands.press(page, button(section(page), loaded ? 'Load sample' : 'Remove sample'))
  await expect(button(section(page), loaded ? 'Remove sample' : 'Load sample')).toBeVisible(CHANGE)
  await expect.poll(() => read(service, 'simulation', 'sample_loaded'), CHANGE).toBe(loaded)
}

/**
 * The live view, on the View tab, even and white on the empty slide: the slide taken off in
 * Settings › Simulation, as the wizard's camera step takes it off, judged, and put back.
 */
async function viewIsEvenAndWhite(page: Page, service: Service, hands: Hands) {
  await onStage(page, service, hands, false)
  await goTo(page, hands, 'View')
  await shown(page, 'View', FIRST_LOAD)
  await expect(page.locator('main .live-image')).toHaveAttribute('data-status', 'live', FIRST_LOAD)
  const frame = await evenAndWhite(page, service)
  noted('the live view, even and white', said(frame))
  await onStage(page, service, hands, true)
}

/** When a calibration was made, as Settings › Calibration says it, in the tests' locale. */
const WHEN = new Intl.DateTimeFormat('en-GB', {
  dateStyle: 'medium',
  timeStyle: 'short',
  timeZone: 'UTC',
})

/** Settings › Calibration: each calibration calibrated, and when it was made, as its record says. */
async function listedInSettings(page: Page, service: Service, hands: Hands) {
  await goTo(page, hands, 'Settings')
  await inSection(page, hands, 'Calibration')
  const stage = (await record(service, 'calibration.stage'))?.values as
    Record<'z_direction' | 'range', { made: string }> | undefined
  const camera = (await record(service, 'calibration.camera'))?.values as
    { made: string } | undefined
  const mapping = (await record(service, 'calibration.camera_stage_mapping'))?.values as
    { made: string } | undefined
  const made = [stage?.z_direction.made, stage?.range.made, camera?.made, mapping?.made]
  await expect(section(page).locator('.entry .state')).toHaveText(
    made.map((at) => `Calibrated on ${WHEN.format(new Date(at ?? Number.NaN))}.`),
    CHANGE,
  )
}

/** What the mapping's record says of the image on the stage. */
interface Geometry {
  readonly pixel_um: number
  readonly rotation_deg: number
  readonly mirrored: boolean
}

/** The mapping the service measured, held to the truths: its turn, mirror and pixel. */
async function mappedAsTrue(service: Service): Promise<void> {
  const mapped = (await record(service, 'calibration.camera_stage_mapping'))?.values
  const geometry = mapped?.geometry as Geometry | undefined
  const truth = await truths(service)
  expect(geometry, JSON.stringify(mapped)).toBeDefined()
  const turned = ((geometry?.rotation_deg ?? 0) - truth.camera.mount_rotation_deg + 540) % 360
  expect(Math.abs(turned - 180), `turned ${geometry?.rotation_deg}°`).toBeLessThan(1)
  expect(geometry?.mirrored).toBe(truth.camera.mount_flipped)
  expect(
    Math.abs((geometry?.pixel_um ?? 0) / truth.camera.pixel - 1),
    `a pixel ${geometry?.pixel_um} µm, truly ${truth.camera.pixel}`,
  ).toBeLessThan(0.02)
}

/** The range the service measured, held to the truths: each end of x and y, within 1 %. */
async function rangeAsTrue(service: Service): Promise<void> {
  const stage = (await record(service, 'calibration.stage'))?.values
  const range = stage?.range as Record<'x' | 'y', { travel_um: number }> | undefined
  const truth = await truths(service)
  for (const axis of ['x', 'y'] as const) {
    const end = axisOf(truth, axis).end
    expect(end, `${axis} has an end`).not.toBeNull()
    const span = (end?.max ?? 0) - (end?.min ?? 0)
    const travel = range?.[axis].travel_um ?? 0
    expect(Math.abs(travel / span - 1), `${axis} travels ${travel} µm of ${span}`).toBeLessThan(
      0.01,
    )
  }
}

/** The carriage truly in the middle of the stage's ends, within its play, once recentred. */
async function inTheMiddle(service: Service): Promise<void> {
  const truth = await truths(service)
  const at = (await cameraTruth(service)).stage
  for (const axis of ['x', 'y'] as const) {
    const { end, play_um } = axisOf(truth, axis)
    const middle = ((end?.min ?? 0) + (end?.max ?? 0)) / 2
    expect(Math.abs(at[axis] - middle), `the carriage's ${axis} at ${at[axis]} µm`).toBeLessThan(
      play_um + 6,
    )
  }
}

// Step 1.

/**
 * Before the checkpoint: the empty slide as the conditions leave it, uneven and warm, as the
 * simulator draws it, so that what step 1 corrects is seen to be there. The slide is taken off and
 * put back straight, as no person's step.
 */
export async function asConditioned(page: Page, service: Service): Promise<void> {
  await invoke(service, 'simulation', 'remove_sample')
  const frame = await nextFrame(page, service)
  await invoke(service, 'simulation', 'load_sample')
  noted('the empty slide, uncalibrated', said(frame))
  expect(frame.worst, said(frame)).toBeGreaterThan(0.1)
  expect(castOf(frame), said(frame)).toBeGreaterThan(0.1)
}

/**
 * Step 1: calibrated from the wizard, which opens by itself; then the live view even and white.
 * What was found looks as its baseline in `theme`, its findings taken out of the layout by
 * looks.css, as their numbers are measured, and axe finds nothing on the wizard's first and last
 * steps.
 */
export async function calibratedFromTheWizard(
  page: Page,
  service: Service,
  hands: Hands,
  theme: Theme,
) {
  await page.goto('/')
  const welcome = wizard(page, 'Welcome to your microscope')
  await expect(welcome).toBeVisible(FIRST_LOAD)
  await expect(welcome.locator('.tasks .name')).toHaveText(TASKS)
  await expect(welcome).toContainText('Step 1 of 6.')
  await axe(page)
  await hands.press(page, button(welcome, 'Start'))

  // The z direction: a move up, and which way the carriage truly went, as the truths say.
  const z = wizard(page, 'Calibration: the stage’s z direction')
  await hands.press(page, button(z, 'Move z up'))
  const question = z.getByRole('group', { name: 'Which way did the stage go?' })
  await expect(question).toBeVisible(A_RUN)
  const reversed = axisOf(await truths(service), 'z').reversed
  await expect(z).toContainText(`its carriage went ${reversed ? 'down' : 'up'} by 100 µm.`)
  await hands.press(page, button(question, reversed ? 'Down' : 'Up'))
  await expect(z).toContainText('Confirming the z direction: done', A_RUN)
  await expect(z).toContainText('a move up goes up.')
  expect(await read(service, 'stage', 'axis_inverted')).toEqual({ x: false, y: false, z: reversed })
  await hands.press(page, button(z, 'Next'))

  // The range: each end found by the image, the stage recentred and zeroed there.
  const range = wizard(page, 'Calibration: the stage’s range')
  await hands.press(page, button(range, 'Measure the range'))
  await expect(range).toContainText('Measuring the range: done', A_RUN)
  await expect(range).toContainText('The zero is set at the middle.')
  await rangeAsTrue(service)
  await inTheMiddle(service)
  await hands.press(page, button(range, 'Next'))

  // The camera: the slide taken off, its calibration, then its darks with the light off.
  const camera = wizard(page, 'Calibration: the camera')
  const off = button(camera, 'Take the specimen off')
  await hands.press(page, off)
  await expect(off).toBeHidden(A_RUN)
  await hands.press(page, button(camera, 'Calibrate the camera'))
  await expect(camera).toContainText('Calibrating the camera: done', A_RUN)
  await expect(camera).toContainText(/Exposure \d+\.\d\d ms, gain \d+\.\d\d\./)
  await expect(camera).toContainText('One master dark.')
  await expect(camera).toContainText('The flat applies, with its dark.')
  expect(await read(service, 'illumination', 'led_on')).toBe(true)
  await hands.press(page, button(camera, 'Next'))

  // The mapping: the slide back, focused, and the image followed as the stage moves.
  const mapping = wizard(page, 'Calibration: camera to stage')
  const back = button(mapping, 'Put the specimen back')
  await hands.press(page, back)
  await expect(back).toBeHidden(A_RUN)
  await hands.press(page, button(mapping, 'Autofocus'))
  await expect(mapping).toContainText('Autofocus: done', A_RUN)
  await hands.press(page, button(mapping, 'Map the camera to the stage'))
  await expect(mapping).toContainText('Mapping the camera to the stage: done', A_RUN)
  await expect(mapping).toContainText(/A pixel is 0\.2\d\d µm on the stage\./)
  await mappedAsTrue(service)
  await hands.press(page, button(mapping, 'Next'))

  const done = wizard(page, 'Calibration: what was found')
  await expect(done.getByRole('heading', { level: 3 })).toHaveText(TASKS)
  await expect(done.locator('.state')).toHaveText(TASKS.map(() => /^Calibrated:/))
  await axe(page)
  await expect(done).toHaveScreenshot(`found-${theme}.png`, { stylePath: LOOKS })
  await hands.press(page, button(done, 'Finish'))
  await expect(page.getByRole('dialog')).toHaveCount(0)

  await listedInSettings(page, service, hands)
  await viewIsEvenAndWhite(page, service, hands)
}

// Step 2.

/** The point brought to the middle: a fifth of the frame across and a quarter down. */
export const AT = { x: 0.2, y: 0.25 }

/** 2 % of the frame's width, pixels: how far from the middle the point may land. */
export const MISS = 0.02

/** The live image on Control. */
export const liveImage = (page: Page) => page.locator('.control-tab .live-image')

/** Double-clicks the live image at `at`, shares of its frame from its middle (P3.10's). */
export async function doubleClick(page: Page, at: Point) {
  const canvas = liveImage(page).locator('canvas')
  const { box, image } = await canvas.evaluate((element) => {
    const drawn = element as unknown as {
      getBoundingClientRect(): { left: number; top: number; width: number; height: number }
      width: number
      height: number
    }
    const rect = drawn.getBoundingClientRect()
    return {
      box: { x: rect.left, y: rect.top, width: rect.width, height: rect.height },
      image: { width: drawn.width, height: drawn.height },
    }
  })
  const scale = Math.min(box.width / image.width, box.height / image.height)
  await page.mouse.dblclick(
    box.x + box.width / 2 + at.x * image.width * scale,
    box.y + box.height / 2 + at.y * image.height * scale,
  )
}

/** The mapping's record: its matrix, and the frames it was measured in. */
export async function measured(
  service: Service,
): Promise<{ matrix: Matrix; width: number; height: number }> {
  const values = (await record(service, 'calibration.camera_stage_mapping'))?.values
  const setup = values?.setup as { width: number; height: number }
  return { matrix: values?.image_to_stage as Matrix, width: setup.width, height: setup.height }
}

/** The Move to fields, and Move. */
const moveTo = (page: Page, axis: 'x' | 'y' | 'z') =>
  page.getByRole('group', { name: 'Move to' }).getByLabel(axis, { exact: true })

/**
 * The stage moved to `to`, µm, by Control's Move to: each field typed in, and Enter in the last,
 * by pointer or by keyboard alone; once it has gone there, within `within` µm, its step, and is
 * still.
 */
export async function movedTo(
  page: Page,
  service: Service,
  hands: Hands,
  to: Partial<Record<'x' | 'y' | 'z', number>>,
  within = 0.5,
) {
  const axes = (['x', 'y', 'z'] as const).filter((axis) => to[axis] !== undefined)
  for (const axis of axes) {
    const text = (to[axis] ?? 0).toFixed(1)
    const box = moveTo(page, axis)
    if (hands.by === 'pointer') {
      await box.click()
      await box.fill(text)
    } else {
      await tabTo(page, box)
      await page.keyboard.press('ControlOrMeta+A')
      await page.keyboard.type(text)
    }
  }
  await page.keyboard.press('Enter')
  await expect
    .poll(async () => {
      const now = await position(service)
      return axes.every((axis) => Math.abs(now[axis] - (to[axis] ?? 0)) <= within)
    }, MOVING)
    .toBe(true)
  await still(service)
}

/**
 * Step 2: a point of the live image brought to the middle, within 2 % of the image's width, the
 * camera turned and mirrored on its mount: by a double-click, or by keyboard alone, by Move to,
 * the move the mapping's record gives; where it truly lands judged by the truths. Then a capture,
 * by **Capture** or `c`, and its card in the Gallery.
 */
export async function doubleClickToMove(page: Page, service: Service, hands: Hands) {
  await goTo(page, hands, 'Control')
  await shown(page, 'Control', FIRST_LOAD)
  await expect(liveImage(page)).toHaveAttribute('data-status', 'live', FIRST_LOAD)
  const { matrix, width, height } = await measured(service)
  const truth = await truths(service)
  const from = (await cameraTruth(service)).stage
  const point = { x: AT.x * width, y: AT.y * height }
  if (hands.by === 'pointer') {
    const before = await position(service)
    await doubleClick(page, AT)
    await expect
      .poll(async () => {
        const now = await position(service)
        return now.x !== before.x || now.y !== before.y
      }, MOVING)
      .toBe(true)
    await still(service)
  } else {
    // The move the mapping's record gives for the point, as `Mapping::to_middle` makes it.
    const [[a, b], [c, d]] = matrix
    const at = await position(service)
    const to = { x: at.x - (a * point.x + b * point.y), y: at.y - (c * point.x + d * point.y) }
    await movedTo(page, service, hands, to)
  }
  const to = (await cameraTruth(service)).stage
  const now = landed(point, { x: to.x - from.x, y: to.y - from.y }, truth.image_to_stage)
  const miss = Math.hypot(now.x, now.y)
  noted(
    'the point brought to the middle',
    `${miss.toFixed(1)} pixels from it, of ${(MISS * width).toFixed(0)}`,
  )
  expect(miss, `the point ${miss.toFixed(1)} px from the middle`).toBeLessThan(MISS * width)

  // A capture, and its card.
  const capture = region(page, 'Capture')
  if (hands.by === 'pointer') {
    await button(capture, 'Capture').click()
  } else {
    await outOfFields(page)
    await page.keyboard.press('c')
  }
  const name = await capturedName(page)
  const where = await position(service)
  await goTo(page, hands, 'Gallery')
  await shown(page, 'Gallery')
  const card = page.getByRole('list', { name: 'Datasets' }).getByRole('article', { name })
  await expect(card).toBeVisible(CHANGE)
  await expect(card.getByText('Capture', { exact: true })).toBeVisible()
  await expect(field(card, 'Size')).toHaveText('1600 × 1200 px')
  const shownAt = field(card, 'Position')
  await expect(shownAt).toHaveText(TENTHS)
  const shownText = (await shownAt.textContent()) ?? ''
  expect(
    tenthsOf(shownText, where),
    `${shownText}, where the stage is at ${JSON.stringify(where)}`,
  ).toBe(true)
  await axe(page)
}

/** A position as a dataset's card shows it, each axis to a tenth of a µm. */
const TENTHS = /^\((-?\d+\.\d), (-?\d+\.\d), (-?\d+\.\d)\) µm$/

/**
 * Whether `shown`, a card's position, is `at` to a tenth of a µm on each axis: within half a
 * tenth of it, and a float's rounding. The text is the service's, and its Rust rounds a tie to
 * even, as 1.25 to 1.2, and a value just below zero to `-0.0`, where JavaScript's `toFixed` rounds
 * a tie up and gives `0.0`. So the numbers are compared, not the text made here (P0.01's notes,
 * M3's close: a z of 1.25 µm once failed the text).
 */
export function tenthsOf(shown: string, at: Position): boolean {
  const said = TENTHS.exec(shown)
  if (said === null) return false
  const axes = [at.x, at.y, at.z]
  return axes.every((um, i) => Math.abs(Number(said[i + 1]) - um) <= 0.05 + 1e-9)
}

// Step 3.

/** Step 3: autofocus from 50 µm out, by its button or `a`; then a z-stack and a smart stack. */
export async function autofocusAndStacks(page: Page, service: Service, hands: Hands) {
  await goTo(page, hands, 'Control')
  await shown(page, 'Control')
  const focus = (await cameraTruth(service)).in_focus_z
  await movedTo(page, service, hands, { z: focus + 50 })
  const part = region(page, 'Focus')
  if (hands.by === 'pointer') {
    await button(part, 'Autofocus').click()
  } else {
    await outOfFields(page)
    await page.keyboard.press('a')
  }
  await expect(part.locator('.notice')).toContainText('In focus', A_RUN)
  await expect(part.locator('.notice')).toContainText('µm from where it started.')
  const at = (await position(service)).z
  const off = at - (await cameraTruth(service)).in_focus_z
  noted(
    'autofocus from 50 µm out',
    `${off.toFixed(2)} µm from the focus, of ±${(DEPTH_OF_FIELD / 2).toFixed(2)}`,
  )
  expect(Math.abs(off), `the stage ${off.toFixed(2)} µm from the focus`).toBeLessThanOrEqual(
    DEPTH_OF_FIELD / 2,
  )

  for (const [workflow, input] of Object.entries(STACKS)) {
    if (hands.by === 'pointer') await fromDocs(page, service, workflow, input)
    else {
      // As the script's request makes it: the app has no control for the stacks.
      const started = await begun(service, workflow, 'run', input)
      await finished(service, started)
    }
  }
  await goTo(page, hands, 'Gallery')
  await shown(page, 'Gallery')
  for (const input of Object.values(STACKS)) {
    const card = page
      .getByRole('list', { name: 'Datasets' })
      .getByRole('article', { name: input.settings.name })
    await expect(card).toBeVisible(CHANGE)
    await expect(card.getByText('Z-stack', { exact: true })).toBeVisible()
  }
  await axe(page)
}

/** A workflow's run, ended, its job succeeded: within a run's bound, not a job's. */
async function finished(service: Service, started: { id: string; status: string }) {
  let now: { id: string; status: string; output?: unknown; error?: unknown } = started
  await expect
    .poll(async () => {
      if (now.status === 'pending' || now.status === 'running') {
        const answer = await fetch(`${service.url}${API_PREFIX}/action_invocations/${now.id}`)
        now = (await answer.json()) as typeof now
      }
      return now.status === 'completed' ? now.status : `${now.status}: ${JSON.stringify(now)}`
    }, A_RUN)
    .toBe('completed')
  expect(now.output).toMatchObject({ state: 'succeeded' })
}

/**
 * `workflow`'s run, from the service's API page, which About opens in a new tab, as Checkpoint A
 * ran its spiral scan: Try it out, its settings, Execute; then its invocation followed to its end.
 */
async function fromDocs(page: Page, service: Service, workflow: string, input: unknown) {
  await goTo(page, POINTER_ONLY, 'About')
  const opening = page.waitForEvent('popup')
  await page.getByRole('link', { name: 'The service’s API (opens in a new tab)' }).click()
  const docs = await opening
  await docs.goto(new URL(runDocs(workflow), docs.url()).href)
  const run = docs.locator(`#operations-default-start_action_api_v1_${workflow}_run_post`)
  await button(run, 'Try it out').click()
  await run.locator('textarea.body-param__text').fill(JSON.stringify(input, null, 2))
  await button(run, 'Execute').click()
  const answer = run.locator('.live-responses-table tbody')
  await expect(answer.locator('.response-col_status')).toHaveText('201', CHANGE)
  const text = (await answer.locator('.response-col_description').textContent()) ?? ''
  const id = /"id": "([0-9a-f-]{36})"/.exec(text)?.[1]
  expect(id, text).toBeDefined()
  await finished(service, { id: id ?? '', status: 'pending' })
  await docs.close()
  await page.bringToFront()
}

/** The pointer's hands, for what only a pointer does here. */
const POINTER_ONLY: Hands = {
  by: 'pointer',
  press: (_page, target) => target.click(),
  type: async () => {
    throw new Error('not here')
  },
  choose: async () => {
    throw new Error('not here')
  },
}

// Step 4.

/** Step 4: each calibration again on its own, from Settings; then the wizard, with every task. */
export async function eachFromSettings(page: Page, service: Service, hands: Hands) {
  // The camera's, on clear glass: the slide on, its dust moving with it.
  await slide(page, service, hands, 'Clear glass', 'glass')
  await inSection(page, hands, 'Camera')
  const calibration = labelled(page, 'settings-camera-calibration')
  await asked(page, hands, calibration, 'Run the camera’s calibration')
  await ranWell(calibration, 'Run the camera’s calibration', 'The camera is calibrated')
  const piece = (id: string) => labelled(page, `settings-camera-${id}`)
  for (const [id, label, done] of [
    ['flat', 'Take a flat', 'The flat is taken'],
    ['white-balance', 'Take a white balance', 'The white balance is taken'],
    ['background', 'Measure the background', 'The background is measured'],
  ] as const) {
    await asked(page, hands, piece(id), label)
    await ranWell(piece(id), label, done)
  }
  await hands.press(page, button(piece('dark'), 'Take darks'))
  const darks = page.getByRole('dialog', { name: 'Take darks', exact: true })
  await expect(darks).toContainText('The light is on: it is switched off for the darks')
  await hands.press(page, button(darks, 'Take darks'))
  await ranWell(piece('dark'), 'Take darks', 'The darks are taken')
  expect(await read(service, 'illumination', 'led_on')).toBe(true)
  await axe(page)

  // The colour matrix, on the chart, its middle brought to the view's middle on Control.
  await slide(page, service, hands, 'Colour chart', 'colour_chart')
  await chartInTheMiddle(page, service, hands)
  await goTo(page, hands, 'Settings')
  await inSection(page, hands, 'Camera')
  await asked(page, hands, piece('colour'), 'Fit a colour matrix')
  await ranWell(piece('colour'), 'Fit a colour matrix', 'The colour matrix is fitted')

  // The stage's, on the blobs, which the image follows: each end, then the zero and the backlash
  // applied with the user's word.
  await slide(page, service, hands, 'Blobs', 'blobs')
  await inSection(page, hands, 'Stage')
  const range = labelled(page, 'settings-stage-range')
  await asked(page, hands, range, 'Measure the range of motion')
  await ranWell(range, 'Measure the range of motion', 'The range of motion is measured')
  await rangeAsTrue(service)
  await asked(page, hands, range, 'Recentre')
  const zero = page.getByRole('dialog', { name: 'Set the zero here?', exact: true })
  await expect(zero).toBeVisible(A_RUN)
  await inTheMiddle(service)
  await hands.press(page, button(zero, 'Set the zero'))
  await expect(range.getByText('The zero is set')).toBeVisible(CHANGE)
  const backlash = labelled(page, 'settings-stage-backlash')
  await asked(page, hands, backlash, 'Measure the backlash')
  await ranWell(backlash, 'Measure the backlash', 'The backlash is measured')
  await hands.press(page, button(backlash, 'Apply it'))
  const compensate = page.getByRole('dialog', { name: 'Compensate for the backlash?', exact: true })
  await expect(compensate).toBeVisible()
  await hands.press(page, button(compensate, 'Apply it'))
  await expect(backlash.getByText('The backlash is compensated')).toBeVisible(CHANGE)
  const truth = await truths(service)
  const steps = (await read(service, 'stage', 'backlash_steps')) as Record<'x' | 'y', number>
  for (const axis of ['x', 'y'] as const) {
    // The stage's 3.2 steps a µm (P1.01): its play, in steps, to a step.
    const play = axisOf(truth, axis).play_um * 3.2
    expect(
      Math.abs(steps[axis] - play),
      `${axis} compensates ${steps[axis]} steps`,
    ).toBeLessThanOrEqual(1.5)
  }
  await axe(page)

  // The mapping's.
  await inSection(page, hands, 'Camera–stage mapping')
  await hands.press(page, button(section(page), 'Calibrate'))
  const calibrate = page.getByRole('dialog', { name: 'Calibrate', exact: true })
  await expect(calibrate).toContainText('Put a sample with plenty of detail under the objective')
  await hands.press(page, button(calibrate, 'Calibrate'))
  await ranWell(section(page), 'Calibrate', 'The camera–stage mapping is calibrated')
  await mappedAsTrue(service)

  await viewIsEvenAndWhite(page, service, hands)

  // The wizard again, from Settings › Calibration, with every task: z confirmed again, and Next
  // past the rest, as each is calibrated, where Next would say Skip for one still to calibrate.
  await goTo(page, hands, 'Settings')
  await inSection(page, hands, 'Calibration')
  await hands.press(page, button(section(page), 'Calibrate…'))
  const welcome = wizard(page, 'Calibrate the microscope')
  await expect(welcome).toBeVisible()
  await expect(welcome).toContainText('every calibration again, in order:')
  await expect(welcome.locator('.tasks .name')).toHaveText(TASKS)
  await axe(page)
  await hands.press(page, button(welcome, 'Start'))
  const z = wizard(page, 'Calibration: the stage’s z direction')
  await hands.press(page, button(z, 'Move z up again'))
  const question = z.getByRole('group', { name: 'Which way did the stage go?' })
  await expect(z).toContainText('its carriage went up by 100 µm.', A_RUN)
  await hands.press(page, button(question, 'Up'))
  await expect(z).toContainText('Confirming the z direction: done', A_RUN)
  await hands.press(page, button(z, 'Next'))
  for (const title of [
    'Calibration: the stage’s range',
    'Calibration: the camera',
    'Calibration: camera to stage',
  ]) {
    await hands.press(page, button(wizard(page, title), 'Next'))
  }
  const done = wizard(page, 'Calibration: what was found')
  await expect(done.getByRole('heading', { level: 3 })).toHaveText(TASKS)
  await hands.press(page, button(done, 'Finish'))
  await expect(page.getByRole('dialog')).toHaveCount(0)
}

/**
 * The colour chart's middle, where its four middle patches meet, brought to the view's middle on
 * Control, as the colour matrix walks the chart from there: by a double-click on it where it is in
 * view, and otherwise, and by keyboard, by Move to; where it is, the truths'.
 */
async function chartInTheMiddle(page: Page, service: Service, hands: Hands) {
  await goTo(page, hands, 'Control')
  await shown(page, 'Control')
  await expect(liveImage(page)).toHaveAttribute('data-status', 'live', FIRST_LOAD)
  const truth = await truths(service)
  const centre = truth.target?.centre
  expect(truth.target?.kind).toBe('colour_chart')
  if (centre === undefined) throw new Error('no chart on the slide')
  const carriage = (await cameraTruth(service)).stage
  const { width, height } = await measured(service)
  const at = inImage(centre, carriage, truth.image_to_stage)
  const share = { x: at.x / width, y: at.y / height }
  if (hands.by === 'pointer' && Math.abs(share.x) < 0.45 && Math.abs(share.y) < 0.45) {
    const before = await position(service)
    await doubleClick(page, share)
    await expect
      .poll(async () => {
        const now = await position(service)
        return now.x !== before.x || now.y !== before.y
      }, MOVING)
      .toBe(true)
    await still(service)
  } else {
    const now = await position(service)
    await movedTo(page, service, hands, {
      x: now.x + centre.x - carriage.x,
      y: now.y + centre.y - carriage.y,
    })
  }
  const there = (await cameraTruth(service)).stage
  const off = Math.hypot(there.x - centre.x, there.y - centre.y)
  // Within a tenth of a patch's 150 µm: the walk measures a square 80 µm across in each.
  expect(off, `the view's middle ${off.toFixed(1)} µm from the chart's`).toBeLessThan(15)
}
