// The Slide Scan tab (P4.07), after microscope's `web/tests/unit/scan/SlideScanPage.spec.ts`: the
// scans offered by name with their blurbs, the one chosen kept, its settings as it serves their
// panel without its own button; a scan started once its settings are kept, and said as its log
// tells it: its images taken, its time, what it does, its log; its live mosaic growing, outlined,
// the live image until it has one, and for a stack, which has none; Cancel, which keeps the focus
// and says it is cancelling until the scan has stopped; its end, in the workflow's words, with its
// stitched image, the scan in the Gallery and its ZIP, until the tab is set up again; one started
// elsewhere picked up as the status lists it; and one refused, said beside the form. The lines,
// jobs, outlines and datasets are those of runs on the simulators (testing.ts).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { LONGEST_POLL } from '../../api'
import { json } from '../../api/testing'
import { mountWith, type Mounted, type Run } from '../../server-ui/testing'
import { press, until } from '../../ui/testing'
import SlideScan from '../../views/SlideScan.vue'
import { Decoder, Observers } from '../live-image/testing'
import { EVERY } from '../status'
import { PREFERENCES_KEY } from './preferences'
import {
  CANCELLED,
  DONE,
  DONE_DATASET,
  FOUR_TILES,
  HISTO,
  ONE_TILE,
  ScanService,
  Z_STACK,
  doneJob,
  scanJob,
  zStackJob,
} from './testing'

/** The histo scan's job, as its first line names it. */
const HISTO_JOB = '01a2d2a3-7892-76c3-85ff-3da34e2e9145'

const mounted: Mounted[] = []
/** The object URLs made for the mosaic's pictures, and those let go. */
let made: Blob[] = []
let revoked: string[] = []

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
  vi.setSystemTime(new Date('2027-01-01T19:02:00Z'))
  localStorage.clear()
  new Decoder()
  new Observers()
  made = []
  revoked = []
  vi.spyOn(URL, 'createObjectURL').mockImplementation((blob: Blob | MediaSource) => {
    made.push(blob as Blob)
    return `blob:mosaic-${made.length}`
  })
  vi.spyOn(URL, 'revokeObjectURL').mockImplementation((url: string) => void revoked.push(url))
})
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  vi.useRealTimers()
  vi.restoreAllMocks()
  localStorage.clear()
  document.body.innerHTML = ''
})

function open(service: ScanService): Mounted {
  const m = mountWith(service, SlideScan)
  mounted.push(m)
  return m
}

/** `element`'s words, as a reader reads them. */
const words = (element: Element | null | undefined) =>
  element?.textContent?.replace(/\s+/g, ' ').trim() ?? ''

/** The pane's part whose heading is `name`, if it shows. */
const part = (m: Mounted, name: string) =>
  m.all<HTMLElement>('.pane > section.part').find((one) => words(one.querySelector('h2')) === name)

/** The button named `label` in `within`. */
function button(label: string, within: ParentNode = document.body): HTMLButtonElement {
  const found = [...within.querySelectorAll<HTMLButtonElement>('button')].find(
    (one) => one.getAttribute('aria-label') === label || words(one) === label,
  )
  if (found === undefined) throw new Error(`no button ${label}`)
  return found
}

/** The labels of the form's fields. */
const labels = (m: Mounted) => m.all('.pane label').map((one) => words(one))

/** What the fact `name` says. */
const fact = (m: Mounted, name: string) => words(m.find(`[data-fact="${name}"]`))

/** The notices in the pane, each its title and its words. */
const notices = (m: Mounted) =>
  m
    .all('.pane .notice')
    .map((one) =>
      `${words(one.querySelector('.title'))} ${words(one.querySelector('.text'))}`.trim(),
    )

/** The service's runs followed: a poll of each read. */
const polled = () => vi.advanceTimersByTimeAsync(LONGEST_POLL)

/** The form's choice of workflow. */
function workflowSelect(m: Mounted): HTMLElement {
  const named = m.all<HTMLLabelElement>('.pane label').find((one) => words(one) === 'Scan workflow')
  const control = named === undefined ? null : document.getElementById(named.htmlFor)
  if (control === null) throw new Error('no choice of workflow')
  return control
}

/** The workflow chosen, as the form's select shows it. */
const chosen = (m: Mounted) => words(workflowSelect(m))

/** The workflow named `name` chosen, from the keyboard; the names offered. */
async function choose(m: Mounted, name?: string): Promise<string[]> {
  press(workflowSelect(m), 'Enter')
  const options = await until(() => {
    const found = m.all('[role="option"]')
    expect(found.length).toBeGreaterThan(0)
    return found
  })
  const named = options.map((one) => words(one))
  if (name !== undefined) options.find((one) => words(one) === name)!.click()
  return named
}

/** The tab, its form drawn for the workflow its Start names. */
async function ready(service = new ScanService(), label = 'Start the scan') {
  const m = open(service)
  const start = await until(() => {
    const found = button(label)
    workflowSelect(m)
    return found
  })
  return { service, m, start }
}

/** Start pressed, and the run it asked for, once the tab shows it. */
async function started(service: ScanService, m: Mounted, start: HTMLButtonElement) {
  const before = service.scans().length
  start.focus()
  start.click()
  const run = await until(() => {
    const all = service.scans()
    expect(all.length).toBeGreaterThan(before)
    return all[before]!
  })
  await until(() => expect(part(m, 'Scanning')).toBeDefined())
  return run
}

/** `lines` said in `run`'s log, and read. */
async function say(service: ScanService, run: Run, lines: readonly (readonly [string, string])[]) {
  service.say(run, lines)
  await polled()
}

describe('the form', () => {
  it('offers the scans the service serves, by name, the histo scan first chosen, with its blurb', async () => {
    const { m } = await ready()
    expect(m.find('h1').textContent).toBe('Slide Scan')
    expect(chosen(m)).toBe('Histo scan')
    // Its blurb, under the choice, describes it.
    const select = workflowSelect(m)
    const hint = document.getElementById(select.getAttribute('aria-describedby') ?? '')
    expect(words(hint)).toMatch(/^Scans a tissue section from where the stage is/)
    // Its settings, as it serves their panel, without its own button: the tab's Start runs it.
    await until(() => expect(labels(m)).toEqual(['Scan workflow', 'Range', 'Stitch automatically']))
    expect(m.all('.pane button').filter((one) => words(one) === 'Start the scan')).toHaveLength(1)
    // The choices, by name: those listed in `scan` whose Thing is served.
    expect(await choose(m)).toEqual(['Histo scan', 'Snake scan', 'Spiral scan', 'Z-stack'])
  })

  it('keeps the scan chosen for the next visit, each with its own settings and its own Start', async () => {
    const { m } = await ready()
    await choose(m, 'Snake scan')
    await until(() => expect(chosen(m)).toBe('Snake scan'))
    await until(() =>
      expect(labels(m)).toEqual([
        'Scan workflow',
        'Columns',
        'Rows',
        'At each field',
        'Stitch automatically',
      ]),
    )
    expect(JSON.parse(localStorage.getItem(PREFERENCES_KEY) ?? '{}')).toMatchObject({
      workflow: 'snake_workflow',
    })
    m.unmount()
    mounted.splice(0)
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ workflow: 'z_stack' }))
    const again = await ready(new ScanService(), 'Take a z-stack')
    expect(chosen(again.m)).toBe('Z-stack')
  })

  it('starts a workflow with no settings, saying it has none', async () => {
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ workflow: 'spiral_scan' }))
    const { m } = await ready()
    expect(words(m.find('.pane .said'))).toBe('It has no settings to set.')
  })
})

describe('a scan', () => {
  it('starts once its settings are kept, and shows how it goes, its mosaic growing', async () => {
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ workflow: 'snake_workflow' }))
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    expect(run.thing).toBe('snake_workflow')
    expect(run.input).toEqual({ settings: {} })
    expect(document.activeElement).toBe(m.find('#slide-scan-running'))
    expect(fact(m, 'workflow')).toBe('Snake scan')
    expect(words(m.find('.doing'))).toBe('Waiting its turn for the instrument…')
    expect(fact(m, 'taken')).toBe('–')
    expect(m.all('.live-image')).toHaveLength(1)
    await say(service, run, DONE.log)
    expect(fact(m, 'taken')).toBe('0 of 4')
    expect(words(m.find('.doing'))).toBe(
      'Site 1 of 4, at (0, 0) µm: 0 images taken: Attempt 1: plane 2 at -16.0 µm',
    )
    // Timed from its job's start, by the service's clock.
    vi.setSystemTime(new Date('2027-01-01T19:02:12.2Z'))
    await vi.advanceTimersByTimeAsync(1_000)
    expect(fact(m, 'ran')).toBe('0:00:11')
    // Its dataset made, its mosaic not yet drawn: the live image still shows.
    service.holds({ ...DONE_DATASET, state: 'writing', frames: 0 })
    await say(service, run, DONE.first.slice(0, 2))
    await until(() => expect(fact(m, 'name')).toBe(DONE_DATASET.name))
    expect(m.all('.live-image')).toHaveLength(1)
    // Drawn, as the Gallery tells its change: the mosaic shows, outlined.
    service.draws(DONE.dataset, 1, ONE_TILE)
    service.holds({ ...DONE_DATASET, state: 'writing', frames: 1 })
    service.changed(DONE.dataset)
    const picture = await until(() => m.find<HTMLImageElement>('.mosaic img'))
    expect(picture.getAttribute('src')).toBe('blob:mosaic-1')
    expect(picture.alt).toBe(`${DONE_DATASET.name}’s mosaic: 1 image drawn`)
    expect(m.all('.live-image')).toHaveLength(0)
    expect(m.all('.mosaic [data-outlines] rect')).toHaveLength(1)
    expect(words(m.find('.mosaic [data-outlines] text'))).toBe('1')
    await say(service, run, DONE.first.slice(2))
    expect(fact(m, 'taken')).toBe('1 of 4')
    expect(words(m.find('.doing'))).toBe(
      'Site 2 of 4, at (249.579, 0.004) µm: 1 image taken: Attempt 1: plane 3 at -13.7 µm',
    )
    // Its log, as it comes, the workflow's own lines without the names the server gives them.
    expect(m.find('[role="log"]').getAttribute('aria-label')).toBe('The scan’s log')
    const lines = m.all('[role="log"] li .message').map((one) => words(one))
    expect(lines).toContain('Site 1 (column 1, row 1) at (0, 0) µm: in focus at 0.354 µm, 1 image')
    // Grown: the picture before is let go.
    service.draws(DONE.dataset, 4, FOUR_TILES)
    service.changed(DONE.dataset)
    await until(() => expect(m.all('.mosaic [data-outlines] rect')).toHaveLength(4))
    expect(m.find<HTMLImageElement>('.mosaic img').getAttribute('src')).toBe('blob:mosaic-2')
    expect(revoked).toEqual(['blob:mosaic-1'])
  })

  it('draws the outline of the picture shown, fetching the older again where they differ', async () => {
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ workflow: 'snake_workflow' }))
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    service.holds({ ...DONE_DATASET, state: 'writing', frames: 1 })
    // Its first outline answered as it was before the picture's last frame was drawn.
    let outlines = 0
    service.server.routes.set(`GET /api/v1/mosaics/${DONE.dataset}/tiles`, () => {
      outlines += 1
      return json(outlines === 1 ? ONE_TILE : FOUR_TILES)
    })
    service.draws(DONE.dataset, 4, FOUR_TILES)
    await say(service, run, [...DONE.log, ...DONE.first])
    await until(() => expect(m.all('.mosaic [data-outlines] rect')).toHaveLength(4))
    expect(outlines).toBe(2)
    // Turned off, the outlines go, and stay off for the next visit.
    const toggle = m.find<HTMLButtonElement>('.mosaic [role="switch"]')
    toggle.click()
    await until(() => expect(m.all('.mosaic [data-outlines]')).toHaveLength(0))
    expect(JSON.parse(localStorage.getItem(PREFERENCES_KEY) ?? '{}')).toMatchObject({
      outlines: false,
    })
  })

  it('cancels, the button keeping the focus, saying it is cancelling until it has stopped', async () => {
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ workflow: 'snake_workflow' }))
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    service.holds({ id: CANCELLED.dataset, name: 'Snake scan', state: 'writing', frames: 1 })
    await say(service, run, CANCELLED.log)
    // The service takes a moment to stop it: the stage goes back first.
    const routes = service.server.routes
    const path = `DELETE /api/v1/action_invocations/${run.record.id}`
    routes.set(path, () => new Response(null, { status: 204 }))
    const cancel = button('Cancel', part(m, 'Scanning'))
    cancel.focus()
    cancel.click()
    await until(() => expect(words(cancel)).toBe('Cancelling…'))
    expect(cancel.getAttribute('aria-disabled')).toBe('true')
    expect(document.activeElement).toBe(cancel)
    expect(words(m.find('.doing'))).toBe(
      'Cancelling: the scan keeps what it took, and the stage goes back…',
    )
    cancel.click()
    await polled()
    expect(service.server.requests(path)).toHaveLength(1)
    // Still stopping: it says so.
    await say(service, run, CANCELLED.end.slice(0, 4))
    expect(words(cancel)).toBe('Cancelling…')
    service.say(run, CANCELLED.end.slice(4))
    run.end('cancelled')
    service.holds({ id: CANCELLED.dataset, name: 'Snake scan', state: 'incomplete', frames: 1 })
    await polled()
    await until(() => expect(part(m, 'Scan ended')).toBeDefined())
    expect(document.activeElement).toBe(m.find('#slide-scan-ended'))
    await until(() =>
      expect(notices(m)).toEqual([
        'Note: The scan was cancelled It kept 1 image, from 1 site, in 9.4 s. The stage went back to where the scan began.',
      ]),
    )
    expect(m.find<HTMLAnchorElement>('a[data-gallery]').getAttribute('href')).toBe(
      `#/gallery/${CANCELLED.dataset}`,
    )
    expect(m.all('a[data-stitched]')).toHaveLength(0)
    expect(words(m.find('.slide-scan-tab > [role="status"]'))).toBe(
      'The scan was cancelled. It kept 1 image, from 1 site, in 9.4 s. The stage went back to where the scan began.',
    )
  })

  it('ends stitched, as its job says, with its stitched image, the scan and its ZIP', async () => {
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ workflow: 'snake_workflow' }))
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    service.holds(DONE_DATASET)
    service.draws(DONE.dataset, 4, FOUR_TILES)
    await say(service, run, [...DONE.log, ...DONE.first, ...DONE.end])
    expect(words(m.find('.doing'))).toBe('Drawing the mosaic: row 1988 of 1988')
    run.end('completed', doneJob())
    await polled()
    const ended = await until(() => part(m, 'Scan ended')!)
    expect(notices(m)).toEqual([`Done: The scan is done ${DONE.summary}.`])
    expect(words(m.find('[data-stitching]'))).toBe(`${DONE.stitchedSummary}.`)
    expect(fact(m, 'taken')).toBe('4 of 4')
    expect(fact(m, 'sites')).toBe('4')
    expect(fact(m, 'ran')).toBe('0:00:36')
    const stitched = ended.querySelector<HTMLAnchorElement>('a[data-stitched]')!
    expect(stitched.getAttribute('href')).toBe(`#/gallery/${DONE.stitched}`)
    expect(words(stitched)).toBe('Open the stitched image')
    expect(ended.querySelector('a[data-gallery]')?.getAttribute('href')).toBe(
      `#/gallery/${DONE.dataset}`,
    )
    const zip = ended.querySelector<HTMLAnchorElement>('a[data-zip]')!
    expect(zip.href).toBe(`http://tetera.test/api/v1/captures/${DONE.dataset}/zip`)
    // Its mosaic stays, as it finished.
    expect(words(m.find('.mosaic figcaption .drawn'))).toBe('4 images drawn: the scan has finished')
    // Set up again: the form, its heading taking the focus, and the live image.
    button('Set up another scan').click()
    await until(() => expect(part(m, 'New scan')).toBeDefined())
    expect(document.activeElement).toBe(m.find('#slide-scan-new'))
    await until(() => expect(m.all('.live-image')).toHaveLength(1))
    expect(m.all('.mosaic')).toHaveLength(0)
  })

  it('counts a spiral’s images of none planned', async () => {
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    expect(run.thing).toBe('histo_scan_workflow')
    await say(service, run, HISTO)
    expect(fact(m, 'taken')).toBe('1')
    expect(m.find<HTMLProgressElement>('progress').hasAttribute('value')).toBe(false)
  })

  it('shows the live image for a stack, which has no mosaic, counting its planes', async () => {
    localStorage.setItem(PREFERENCES_KEY, JSON.stringify({ workflow: 'z_stack' }))
    const { service, m, start } = await ready(new ScanService(), 'Take a z-stack')
    const run = await started(service, m, start)
    service.holds({
      id: Z_STACK.dataset,
      name: 'Z-stack',
      kind: 'stack',
      state: 'writing',
      frames: 2,
    })
    await say(service, run, Z_STACK.log)
    await until(() => expect(fact(m, 'name')).toBe('Z-stack'))
    expect(fact(m, 'taken')).toBe('2 of 9')
    expect(words(m.find('.doing'))).toBe('Plane 3 of 9 at -4.00 µm')
    // A stack, as the Gallery says: its mosaic isn't asked for as it changes.
    const asked = () => service.server.requests(`GET /api/v1/mosaics/${Z_STACK.dataset}`).length
    const before = asked()
    service.changed(Z_STACK.dataset)
    await vi.advanceTimersByTimeAsync(1_000)
    expect(asked()).toBe(before)
    expect(m.all('.live-image')).toHaveLength(1)
    expect(m.all('.mosaic')).toHaveLength(0)
    run.end('completed', zStackJob())
    await polled()
    await until(() =>
      expect(notices(m)).toEqual([
        'Done: The scan is done Took a z-stack of 9 planes, 2 µm apart, from -8.00 to 8.00 µm.',
      ]),
    )
  })
})

describe('a scan started elsewhere', () => {
  it('is picked up as the status lists it, while the tab shows its form', async () => {
    const { service, m } = await ready()
    const run = await service.startElsewhere('snake_workflow')
    service.say(run, DONE.log.slice(0, 4))
    service.status({ jobs: [scanJob(DONE.job)] })
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() => expect(part(m, 'Scanning')).toBeDefined())
    expect(fact(m, 'workflow')).toBe('Snake scan')
    await polled()
    await until(() => expect(fact(m, 'taken')).toBe('0 of 4'))
    // The status listing the same job again asks no more.
    const lists = service.server.requests('GET /api/v1/snake_workflow/run').length
    await vi.advanceTimersByTimeAsync(EVERY * 3)
    expect(service.server.requests('GET /api/v1/snake_workflow/run')).toHaveLength(lists)
    // Only the scan listed was asked for.
    expect(service.server.requests('GET /api/v1/histo_scan_workflow/run')).toHaveLength(0)
  })
})

describe('a scan that doesn’t start', () => {
  it('is refused while another job holds the instrument, saying which', async () => {
    const { service, m, start } = await ready()
    service.status({ holder: 'Sequence' })
    start.focus()
    start.click()
    await until(() =>
      expect(notices(m)).toEqual([
        'Warning: The microscope is busy Sequence holds the instrument: start the scan once it has finished.',
      ]),
    )
    expect(service.scans()).toHaveLength(0)
    expect(document.activeElement).toBe(start)
  })

  it('isn’t refused while a move holds the instrument for a moment: its job waits its turn', async () => {
    const { service, m, start } = await ready()
    service.status({ moving: true })
    await vi.advanceTimersByTimeAsync(EVERY)
    const run = await started(service, m, start)
    expect(run.thing).toBe('histo_scan_workflow')
    expect(words(m.find('.doing'))).toBe('Waiting its turn for the instrument…')
    expect(notices(m)).toEqual([])
  })

  it('says the workflow’s refusal beside the form, before anything moved', async () => {
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    await say(service, run, HISTO.slice(0, 2))
    run.end(
      'error',
      null,
      'invalid_argument: there is no background for Tetera simulated camera as it is set now, to tell glass from sample: measure the background first',
    )
    await polled()
    await until(() => expect(part(m, 'New scan')).toBeDefined())
    expect(notices(m)).toEqual([
      'Warning: The scan didn’t start There is no background for Tetera simulated camera as it is set now, to tell glass from sample: measure the background first.',
    ])
    expect(document.activeElement).toBe(m.find('#slide-scan-new'))
    // Its job still listed while it finishes: it is looked for once, not at each reading.
    const lists = () => service.server.requests('GET /api/v1/histo_scan_workflow/run').length
    const before = lists()
    service.status({ jobs: [scanJob(HISTO_JOB, 'histo_scan_workflow', 'Histo scan')] })
    await vi.advanceTimersByTimeAsync(EVERY * 3)
    expect(lists()).toBe(before)
  })
})
