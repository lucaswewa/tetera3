// The Sequence tab (P4.08), against the service: tetera-server with the simulated stage, camera
// and light (e2e/api/service.ts), through the dev server, after microscope's
// `web/tests/e2e/sequence.spec.ts`.
//
// A short sequence with autofocus, set up and started by pointer: each autofocus outlasts its
// interval, so its second point is skipped, as its end says and its log, where the workflow's own
// lines come from its job's thread; its first frame shown as it is taken, the autofocus's words in
// its log, and its end, in the Gallery and as a ZIP. One set up and started by keyboard, cancelled
// after its first frame: it says what it kept, and that is in the Gallery, the focus on the
// headings as the parts change. And one started through the API, as a script would: picked up as
// the tab opens, and another as the service's status lists it, while the tab shows its form. Each
// wait is for what the page shows, or for what the service says, never for a time: a bound is where
// a test fails rather than hangs.
import { expect, test } from '../../api/service.js'
import {
  DEVICES,
  begin,
  button,
  datasetOf,
  doing,
  fact,
  field,
  jobs,
  latest,
  link,
  log,
  open,
  part,
  plan,
  reread,
  said,
  set,
  start,
} from './tab.js'

test.use({
  viewport: { width: 1280, height: 800 },
  locale: 'en-GB',
  timezoneId: 'UTC',
  serviceDevices: DEVICES,
})

/**
 * How long a short sequence may take, at most: a bound of failure, not a measure. An autofocus
 * sweeps a step for each frame as they come, and the server renders each on the CPU, a second or
 * more on a machine that builds while it tests, as the Control tab's autofocus spec found.
 */
const RUNNING = { timeout: 600_000 }

/** How long a test that runs a sequence may take, the run and the rest. */
const RUN = 900_000

/** How long a frame, or a cancel, may take, at most: a bound of failure. */
const FRAME = { timeout: 120_000 }

const gallery = (page: import('@playwright/test').Page, name: string) =>
  page.getByRole('list', { name: 'Datasets' }).getByRole('article', { name, exact: true })

test('a short sequence with autofocus runs from the tab by pointer, and ends in the Gallery', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  await open(page, service)
  // Two points a second apart, each focused first over the range as it is at first, the
  // workflow's: the first's autofocus takes longer than two seconds, so the second's interval has
  // passed by the time it is done. On its defaults, as a narrower range has too few frames for an
  // autofocus that sweeps while frames come slowly, as they do on a machine that builds.
  await set(page, {
    interval: '1',
    minutes: '0',
    seconds: '1',
    autofocus: true,
    name: 'e2e-focused',
  })
  await expect(field(page, 'Autofocus range')).toHaveValue('120')
  await expect(plan(page)).toHaveText('2 frames, one every 1 s for 1 s.')
  await start(page).click()
  await expect(part(page, 'Running')).toBeVisible()
  await expect(part(page, 'Running').getByRole('heading', { name: 'Running' })).toBeFocused()
  await expect(doing(page)).toContainText('Point 0: focusing', FRAME)
  await expect(fact(page, 'taken')).toHaveText('0 of 2')
  // Its end: the second point skipped, said.
  const ended = part(page, 'Sequence ended')
  await expect(ended).toBeVisible(RUNNING)
  await expect(said(page)).toContainText('The sequence is done')
  await expect(said(page)).toContainText(
    /Took 1 frame of its 2 points in [0-9.]+ s, skipping point 1\./,
  )
  await expect(fact(page, 'name')).toHaveText('e2e-focused')
  await expect(fact(page, 'taken')).toHaveText('1 of 2')
  await expect(fact(page, 'skipped')).toHaveText('1')
  await expect(fact(page, 'ran')).toHaveText(/^0:0\d:\d\d$/)
  await expect(latest(page).locator('figcaption')).toHaveText(/^Point 0, at 0:0\d:\d\d$/)
  await expect(latest(page).getByRole('img')).toHaveAttribute(
    'alt',
    /^e2e-focused’s newest frame: Point 0, at/,
  )
  // The autofocus's own words in its log, with the rest.
  await expect(log(page)).toContainText('Sweeping')
  await expect(log(page)).toContainText('0%, focusing, 0 of 2: Point 0: focusing')
  // The workflow's own lines, which its job logs on a thread of its own: the skip, as it said it,
  // without the names the server's log gives it.
  const skipped = 'Skipped point 1: its interval passed while the work before it ran'
  await expect(log(page).getByText(skipped, { exact: true })).toHaveCount(1)
  await expect(log(page)).not.toContainText('workflow=')
  // Its ZIP.
  const downloading = page.waitForEvent('download')
  await link(ended, 'Download its ZIP').click()
  const download = await downloading
  expect(download.suggestedFilename()).toMatch(/\.zip$/)
  expect(await download.failure()).toBeNull()
  // In the Gallery, at the dataset's own address.
  const dataset = await datasetOf(page)
  await link(ended, 'Open it in the Gallery').click()
  await expect(page).toHaveURL(new RegExp(`#/gallery/${dataset}$`))
  await expect(page.getByRole('heading', { level: 1, name: 'Gallery' })).toBeVisible()
  await expect(gallery(page, 'e2e-focused')).toBeVisible()
  await expect(gallery(page, 'e2e-focused')).toContainText('1 of 2')
})

test('a sequence set up and started by keyboard is cancelled after its first frame, and what it kept is in the Gallery', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  await open(page, service)
  // A frame every 30 s for 10 minutes, as it is at first, named.
  const name = field(page, 'Name')
  await name.focus()
  await page.keyboard.type('e2e-cancelled')
  await expect(plan(page)).toHaveText('21 frames, one every 30 s for 10 min 00 s.')
  // By Tab from the name to Start, as a reader goes.
  await page.keyboard.press('Tab')
  await expect(start(page)).toBeFocused()
  await page.keyboard.press('Enter')
  await expect(part(page, 'Running').getByRole('heading', { name: 'Running' })).toBeFocused()
  await expect(fact(page, 'taken')).toHaveText('1 of 21', FRAME)
  await expect(doing(page)).toHaveText('Waiting for point 1, at 30 s')
  await expect(fact(page, 'name')).toHaveText('e2e-cancelled')
  await expect(fact(page, 'left')).toHaveText(/^0:09:\d\d$/)
  await expect(latest(page).locator('figcaption')).toHaveText(/^Point 0, at 0:00:0\d$/)
  // Cancelled, the button keeping the focus until the run has stopped.
  const cancel = button(part(page, 'Running'), 'Cancel')
  await cancel.focus()
  await page.keyboard.press('Enter')
  const ended = part(page, 'Sequence ended')
  await expect(ended).toBeVisible(FRAME)
  await expect(ended.getByRole('heading', { name: 'Sequence ended' })).toBeFocused()
  await expect(said(page)).toContainText('The sequence was cancelled')
  await expect(said(page)).toContainText(
    /The sequence kept 1 frame of its 21 points, skipping none, and ran [0-9.]+ s\./,
    FRAME,
  )
  await expect(fact(page, 'taken')).toHaveText('1 of 21')
  await expect(log(page)).toContainText('was cancelled.')
  // To the Gallery by keyboard.
  const dataset = await datasetOf(page)
  await link(ended, 'Open it in the Gallery').focus()
  await page.keyboard.press('Enter')
  await expect(page).toHaveURL(new RegExp(`#/gallery/${dataset}$`))
  await expect(gallery(page, 'e2e-cancelled')).toBeVisible()
  await expect(gallery(page, 'e2e-cancelled')).toContainText('1 of 21')
  // Back on the tab, nothing runs: its form, for another.
  await page.goBack()
  await expect(part(page, 'New sequence')).toBeVisible()
  await expect(start(page)).toBeEnabled()
})

test('a sequence started through the API is picked up as the tab opens, and another as the status lists it', async ({
  page,
  service,
}) => {
  test.setTimeout(RUN)
  // Begun before the tab opens: a frame every 2 s for 2 s.
  const first = await begin(service, { interval_s: 2, duration_s: 2, name: 'e2e-script' })
  await page.addInitScript(() =>
    localStorage.setItem('tetera.look', JSON.stringify({ theme: 'light', accent: 'magenta' })),
  )
  await page.goto('/#/sequence')
  await expect(part(page, 'Running')).toBeVisible(FRAME)
  await expect(fact(page, 'taken')).toHaveText(/ of 2$/, FRAME)
  await expect(part(page, 'Sequence ended')).toBeVisible(RUNNING)
  await expect(said(page)).toContainText('The sequence is done')
  await expect(fact(page, 'name')).toHaveText('e2e-script')
  expect((await reread(service, first)).status).toBe('completed')
  // Set up again, by keyboard, then another begun while the form shows: the status lists its job.
  await button(page, 'Set up another sequence').focus()
  await page.keyboard.press('Enter')
  await expect(part(page, 'New sequence').getByRole('heading')).toBeFocused()
  await expect(start(page)).toBeEnabled()
  const second = await begin(service, { interval_s: 2, duration_s: 2, name: 'e2e-script-2' })
  await expect
    .poll(async () => (await jobs(service)).some((job) => job.kind === 'sequence'), FRAME)
    .toBe(true)
  await expect(part(page, 'Running')).toBeVisible(FRAME)
  await expect(part(page, 'Sequence ended')).toBeVisible(RUNNING)
  await expect(fact(page, 'name')).toHaveText('e2e-script-2')
  expect((await reread(service, second)).status).toBe('completed')
})
