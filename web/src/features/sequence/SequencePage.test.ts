// The Sequence tab (P4.08), after microscope's `web/tests/unit/sequence/SequencePage.spec.ts`: the
// form as the workflow serves its panel, without the panel's own button, the duration in hours,
// minutes and seconds, how many frames it takes said; a run started once its settings are kept,
// and said as its log tells it: the points taken of its points, those skipped, the times from its
// own start, what it does, its log, and its newest frame; Cancel, which keeps the focus; its
// end, in the workflow's words, with the Gallery's link and its ZIP, until the tab is set up again;
// one started elsewhere picked up, as the tab opens and as the status lists it; one that didn't
// start, or stopped before its first frame, said beside the form; the focus following the part
// shown; a run left going as the tab is left, picked up as it is shown again; and a long run's
// first lines gone from its log. The lines and datasets are those of three runs on the simulators
// (testing.ts).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { LONGEST_POLL } from '../../api'
import { json } from '../../api/testing'
import { DEBOUNCE } from '../../server-ui'
import { mountWith, type, type Mounted, type Run } from '../../server-ui/testing'
import { press, until } from '../../ui/testing'
import Sequence from '../../views/Sequence.vue'
import { Decoder, Observers } from '../live-image/testing'
import { EVERY } from '../status'
import { TICK } from './run'
import {
  CANCELLED,
  CANCELLED_DATASET,
  FOCUSED,
  DONE,
  DONE_DATASET,
  SequenceService,
  doneJob,
  frameOf,
  sequenceJob,
} from './testing'

const mounted: Mounted[] = []

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'performance', 'Date'],
  })
  // The browser's clock is months off the runs' own day: a test that times a run puts it there.
  vi.setSystemTime(new Date('2026-06-01T12:00:00Z'))
  localStorage.clear()
  new Decoder()
  new Observers()
})
afterEach(() => {
  for (const m of mounted.splice(0)) m.unmount()
  vi.useRealTimers()
  vi.unstubAllGlobals()
  localStorage.clear()
  document.body.innerHTML = ''
})

function open(service: SequenceService): Mounted {
  const m = mountWith(service, Sequence)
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

/** The field labelled `label` in the form. */
function field(m: Mounted, label: string): HTMLInputElement {
  const named = m.all<HTMLLabelElement>('.pane label').find((one) => words(one) === label)
  const control = named === undefined ? null : document.getElementById(named.htmlFor)
  if (control === null) throw new Error(`no field ${label}`)
  return control as HTMLInputElement
}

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

/** The tab, its form drawn, and its Start. */
async function ready(service = new SequenceService()) {
  const m = open(service)
  const start = await until(() => {
    const found = button('Start the sequence')
    expect(found.disabled).toBe(false)
    expect(m.find('legend').textContent).toBe('Duration')
    return found
  })
  return { service, m, start }
}

/** Start pressed, and the run it asked for, once the tab shows it. */
async function started(service: SequenceService, m: Mounted, start: HTMLButtonElement) {
  const before = service.sequences().length
  start.focus()
  start.click()
  const run = await until(() => {
    const all = service.sequences()
    expect(all.length).toBeGreaterThan(before)
    return all[before]!
  })
  await until(() => expect(part(m, 'Running')).toBeDefined())
  return run
}

/** `lines` said in `run`'s log, and read. */
async function say(
  service: SequenceService,
  run: Run,
  lines: readonly (readonly [string, string])[],
) {
  service.say(run, lines)
  await polled()
}

describe('the form', () => {
  it('is the workflow’s settings as it serves them, without its own button, saying the frames they take', async () => {
    const { service, m } = await ready()
    expect(m.find('h1').textContent).toBe('Sequence')
    expect(words(part(m, 'New sequence')?.querySelector('h2'))).toBe('New sequence')
    const labels = m.all('.pane label').map((one) => words(one))
    expect(labels).toEqual(expect.arrayContaining(['Interval', 'Name']))
    expect(m.all('.pane fieldset legend').map((one) => words(one))).toEqual(['Duration'])
    // The panel's own button is left out: one Start, the tab's.
    expect(m.all('button').filter((one) => words(one) === 'Start the sequence')).toHaveLength(1)
    await until(() =>
      expect(words(m.find('[data-plan]'))).toBe('21 frames, one every 30 s for 10 min 00 s.'),
    )
    // The range shows once autofocus is on.
    expect(labels).not.toContain('Autofocus range')
    service.tell('sequence', 'autofocus', true)
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() =>
      expect(m.all('.pane label').map((one) => words(one))).toContain('Autofocus range'),
    )
  })

  it('takes the duration in hours, minutes and seconds, and says the frames it takes once it is kept', async () => {
    const { service, m } = await ready()
    const [hours, minutes] = m.all<HTMLInputElement>('fieldset input[role="spinbutton"]')
    await until(() => expect([hours?.value, minutes?.value]).toEqual(['0', '10']))
    type(hours!, '1')
    press(hours!, 'Enter')
    await vi.advanceTimersByTimeAsync(DEBOUNCE)
    expect(service.written('duration_s')).toEqual([4_200])
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() =>
      expect(words(m.find('[data-plan]'))).toBe('141 frames, one every 30 s for 1 h 10 min.'),
    )
  })

  it('says so where the service offers no sequences', async () => {
    const service = new SequenceService()
    service.server.routes.set('GET /api/v1/things/', () => json({}))
    service.server.routes.set('GET /api/v1/thing_descriptions/', () => json({}))
    const m = open(service)
    await until(() =>
      expect(notices(m)).toEqual([
        'Warning: This microscope takes no sequences The service doesn’t offer them.',
      ]),
    )
    expect(button('Start the sequence').disabled).toBe(true)
  })
})

describe('a run', () => {
  it('starts once the form’s changes are kept, as it is set, and shows how it goes', async () => {
    const { service, m, start } = await ready()
    type(field(m, 'Name'), 'check-cancel')
    // Pressed before the change is written: it is written first.
    const run = await started(service, m, start)
    expect(service.written('name')).toEqual(['check-cancel'])
    const asked = service.server.received.map(({ method, url }) => `${method} ${url.pathname}`)
    expect(asked.indexOf('PUT /api/v1/sequence/name')).toBeLessThan(
      asked.indexOf('POST /api/v1/sequence/run'),
    )
    expect(run.input).toEqual({ settings: {} })
    // The focus went with the form: the run's heading has it.
    expect(document.activeElement).toBe(m.find('#sequence-running'))
    expect(words(m.find('.doing'))).toBe('Waiting its turn for the instrument…')
    expect(fact(m, 'taken')).toBe('–')
    await say(service, run, CANCELLED.log.slice(0, 1))
    expect(fact(m, 'taken')).toBe('0')
    await say(service, run, CANCELLED.log.slice(1, 5))
    expect(words(m.find('.doing'))).toBe('Point 0: focusing: Sweeping finely about 0.0 µm')
    expect(fact(m, 'taken')).toBe('0 of 21')
    expect(fact(m, 'skipped')).toBe('0')
    expect(m.find('.doing').getAttribute('role')).toBe('status')
    // Its log, as it comes, a line each.
    const log = m.find('[role="log"]')
    expect(log.getAttribute('aria-label')).toBe('The sequence’s log')
    expect(m.all('[role="log"] li .message').map((one) => words(one))).toEqual(
      CANCELLED.log.slice(0, 5).map(([message]) => message),
    )
    // Its dataset made: read from the Gallery, its name and its frame.
    service.holds({ ...CANCELLED_DATASET, state: 'writing', reason: null }, 1)
    await say(service, run, CANCELLED.log.slice(5, 9))
    await until(() => expect(fact(m, 'name')).toBe('check-cancel'))
    expect(fact(m, 'taken')).toBe('1 of 21')
    expect(words(m.find('.doing'))).toBe('Point 1: focusing')
    const frame = await until(() => m.find<HTMLImageElement>('.latest img'))
    expect(frame.getAttribute('src')).toBe(
      `http://tetera.test/api/v1/captures/${CANCELLED.dataset}/frames/0/preview`,
    )
    expect(words(m.find('.latest figcaption'))).toBe('Point 0, at 0:00:00')
    expect(frame.alt).toBe('check-cancel’s newest frame: Point 0, at 0:00:00')
    expect(m.all('.live-image')).toHaveLength(0)
  })

  it('is timed from its own start, the time left until its last point', async () => {
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    const seconds = (clock: string) =>
      clock.split(':').reduce((total, part) => total * 60 + Number(part), 0)
    // Before its dataset is read, from its job's start, as its log says it: how long it has run,
    // but not what is left.
    await say(service, run, CANCELLED.log.slice(0, 3))
    vi.setSystemTime(Date.parse('2027-01-01T08:41:26.506848Z') + 5_000)
    await vi.advanceTimersByTimeAsync(TICK)
    expect(seconds(fact(m, 'ran'))).toBeOneOf([5, 6])
    expect(fact(m, 'left')).toBe('–')
    // Then from its sequence's, the last point 10 minutes after it.
    service.holds({ ...CANCELLED_DATASET, state: 'writing', reason: null }, 1)
    await say(service, run, CANCELLED.log.slice(3, 9))
    await until(() => expect(fact(m, 'name')).toBe('check-cancel'))
    vi.setSystemTime(Date.parse(CANCELLED.started) + 90_000)
    await vi.advanceTimersByTimeAsync(TICK)
    const ran = seconds(fact(m, 'ran'))
    expect(ran).toBeOneOf([90, 91])
    expect(seconds(fact(m, 'left'))).toBe(600 - ran)
    // Each second, said again.
    await vi.advanceTimersByTimeAsync(TICK * 3)
    expect(seconds(fact(m, 'ran'))).toBe(ran + 3)
    expect(seconds(fact(m, 'left'))).toBe(600 - ran - 3)
  })

  it('shows its newest frame that has its preview, the one before until it has', async () => {
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    const writing = { ...CANCELLED_DATASET, state: 'writing', reason: null } as const
    service.holds(writing, 2)
    await say(service, run, CANCELLED.log.slice(0, 9))
    await until(() => expect(words(m.find('.latest figcaption'))).toBe('Point 1, at 0:00:30'))
    expect(service.followsGallery).toBe(true)
    // A third frame, whose preview isn't written yet.
    service.holds(writing, 3)
    service.framesOf.get(CANCELLED.dataset)![2] = frameOf(CANCELLED.dataset, 2, {
      elapsed: 60_000,
      preview: false,
    })
    service.changed(CANCELLED.dataset)
    await vi.advanceTimersByTimeAsync(1_000)
    expect(words(m.find('.latest figcaption'))).toBe('Point 1, at 0:00:30')
    // Its preview written, and told.
    service.framesOf.get(CANCELLED.dataset)![2] = frameOf(CANCELLED.dataset, 2, { elapsed: 60_000 })
    service.changed(CANCELLED.dataset)
    await until(() => expect(words(m.find('.latest figcaption'))).toBe('Point 2, at 0:01:00'))
    // A change to another dataset is another's.
    const reads = service.server.requests('POST /api/v1/gallery/details').length
    service.changed(DONE.dataset)
    await vi.advanceTimersByTimeAsync(1_000)
    expect(service.server.requests('POST /api/v1/gallery/details')).toHaveLength(reads)
  })

  it('shows its workflow’s own lines in its log, without the names the server’s log gives them', async () => {
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    await say(service, run, FOCUSED.log.slice(0, 11))
    const lines = await until(() => {
      const shown = m.all('.log li .message').map((one) => words(one))
      expect(shown).toHaveLength(11)
      return shown
    })
    expect(lines).toContain('Skipped point 1: its interval passed while the work before it ran')
    expect(lines.filter((line) => line.includes('workflow='))).toEqual([])
    expect(fact(m, 'taken')).toBe('0 of 2')
  })

  it('keeps to its dataset once its first lines have gone from its log, as teta-wot keeps its last', async () => {
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    const writing = { ...CANCELLED_DATASET, state: 'writing', reason: null } as const
    service.holds(writing, 2)
    await say(service, run, [...CANCELLED.log, ...CANCELLED.end.slice(0, 2)])
    await until(() => expect(words(m.find('.latest figcaption'))).toBe('Point 1, at 0:00:30'))
    // Its first nine lines gone: the job queued and started, its first progress, its dataset made.
    run.record = { ...run.record, log: run.record.log.slice(9) }
    await polled()
    expect(fact(m, 'taken')).toBe('9 of 21')
    // Its dataset's changes are still its own.
    service.holds(writing, 3)
    service.framesOf.get(CANCELLED.dataset)![2] = frameOf(CANCELLED.dataset, 2, { elapsed: 60_000 })
    service.changed(CANCELLED.dataset)
    await until(() => expect(words(m.find('.latest figcaption'))).toBe('Point 2, at 0:01:00'))
    // Failed now, it ends in its dataset, which has its frames.
    run.end('error', null, 'internal: the camera stopped')
    await polled()
    const ended = await until(() => part(m, 'Sequence ended')!)
    expect(ended.querySelector(`a[href="#/gallery/${CANCELLED.dataset}"]`)).not.toBeNull()
  })

  it('cancels, the button keeping the focus, and ends saying what it kept, in the Gallery', async () => {
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    service.holds({ ...CANCELLED_DATASET, state: 'writing', reason: null }, 9)
    await say(service, run, [...CANCELLED.log, ...CANCELLED.end.slice(0, 2)])
    const cancel = button('Cancel', part(m, 'Running'))
    cancel.focus()
    cancel.click()
    await until(() => expect(words(cancel)).toBe('Cancelling…'))
    expect(cancel.getAttribute('aria-disabled')).toBe('true')
    expect(document.activeElement).toBe(cancel)
    // Pressed again, it asks no more.
    cancel.click()
    await until(() => expect(run.record.status).toBe('cancelled'))
    expect(
      service.server.requests(`DELETE /api/v1/action_invocations/${run.record.id}`),
    ).toHaveLength(1)
    // Cancelled, the service ends the invocation at once, its dataset a moment later.
    await polled()
    const ended = await until(() => part(m, 'Sequence ended')!)
    expect(document.activeElement).toBe(m.find('#sequence-ended'))
    expect(notices(m)).toEqual([
      'Note: The sequence was cancelled It is keeping the frames it took…',
    ])
    service.holds(CANCELLED_DATASET)
    service.changed(CANCELLED.dataset, 'finished')
    await until(() =>
      expect(notices(m)).toEqual([
        'Note: The sequence was cancelled The sequence kept 9 frames of its 21 points, skipping none, and ran 4 min 24 s.',
      ]),
    )
    expect(fact(m, 'name')).toBe('check-cancel')
    expect(fact(m, 'taken')).toBe('9 of 21')
    expect(fact(m, 'skipped')).toBe('0')
    expect(fact(m, 'ran')).toBe('0:04:24')
    const gallery = ended.querySelector<HTMLAnchorElement>('a[data-gallery]')!
    expect(gallery.getAttribute('href')).toBe(`#/gallery/${CANCELLED.dataset}`)
    expect(words(gallery)).toBe('Open it in the Gallery')
    const zip = ended.querySelector<HTMLAnchorElement>('a[data-zip]')!
    expect(zip.href).toBe(`http://tetera.test/api/v1/captures/${CANCELLED.dataset}/zip`)
    expect(zip.hasAttribute('download')).toBe(true)
    // Said to a screen reader wherever the focus is.
    expect(words(m.find('.sequence-tab > [role="status"]'))).toBe(
      'The sequence was cancelled. The sequence kept 9 frames of its 21 points, skipping none, and ran 4 min 24 s.',
    )
    // Set up again: the form, its heading taking the focus.
    button('Set up another sequence').click()
    await until(() => expect(part(m, 'New sequence')).toBeDefined())
    expect(document.activeElement).toBe(m.find('#sequence-new'))
    expect(m.all('.latest')).toHaveLength(0)
    expect(m.all('.live-image')).toHaveLength(1)
  })

  it('ends done, as its job says, with what it took', async () => {
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    service.holds(DONE_DATASET)
    await say(service, run, DONE.log)
    const going = m.find('[role="log"]')
    run.end('completed', doneJob())
    await polled()
    await until(() => expect(part(m, 'Sequence ended')).toBeDefined())
    expect(notices(m)).toEqual([
      'Done: The sequence is done Took 3 frames of its 3 points in 3.1 s, skipping none.',
    ])
    // A scroll of the run's log on its way as it went is let be.
    const warned = vi.spyOn(console, 'warn')
    going.dispatchEvent(new Event('scroll'))
    await vi.advanceTimersByTimeAsync(0)
    expect(warned).not.toHaveBeenCalled()
    expect(fact(m, 'taken')).toBe('3 of 3')
    expect(fact(m, 'skipped')).toBe('0')
    expect(fact(m, 'ran')).toBe('0:00:03')
    expect(m.find<HTMLAnchorElement>('a[data-gallery]').getAttribute('href')).toBe(
      `#/gallery/${DONE.dataset}`,
    )
    expect(m.all('[role="log"] li')).toHaveLength(DONE.log.length)
  })

  it('ends saying the points its job skipped, its last among them, which its progress doesn’t count', async () => {
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    service.holds({ ...DONE_DATASET, frames: 2 })
    // Its log as far as its second frame: its third point's interval passed while it was taken.
    await say(service, run, DONE.log.slice(0, 7))
    const job = doneJob()
    const output = { ...(job.result!.output as object), frames: 2, skipped: [2] }
    run.end('completed', {
      ...job,
      result: {
        ...job.result!,
        summary: 'Took 2 frames of its 3 points in 3.1 s, skipping point 2',
        output,
      },
    })
    await polled()
    await until(() => expect(part(m, 'Sequence ended')).toBeDefined())
    expect(notices(m)).toEqual([
      'Done: The sequence is done Took 2 frames of its 3 points in 3.1 s, skipping point 2.',
    ])
    expect(fact(m, 'taken')).toBe('2 of 3')
    expect(fact(m, 'skipped')).toBe('1')
  })
})

describe('a run started elsewhere', () => {
  it('is picked up as the tab opens, and cancels from it', async () => {
    const service = new SequenceService()
    const run = await service.startElsewhere()
    service.say(run, CANCELLED.log.slice(0, 5))
    const m = open(service)
    await until(() => expect(part(m, 'Running')).toBeDefined())
    await polled()
    await until(() => expect(fact(m, 'taken')).toBe('0 of 21'))
    button('Cancel').click()
    await until(() => expect(run.record.status).toBe('cancelled'))
    await polled()
    // It made no dataset: said beside the form.
    await until(() => expect(part(m, 'New sequence')).toBeDefined())
    expect(notices(m)).toEqual([
      'Note: The sequence was cancelled It was cancelled before its first frame.',
    ])
  })

  it('is picked up as the status lists it, while the tab shows its form', async () => {
    const { service, m } = await ready()
    const lists = service.server.requests('GET /api/v1/sequence/run').length
    const run = await service.startElsewhere()
    service.say(run, DONE.log.slice(0, 3))
    service.statusAt('2027-01-01T08:40:41Z', { jobs: [sequenceJob(DONE.job, DONE.jobStarted)] })
    await vi.advanceTimersByTimeAsync(EVERY)
    await until(() => expect(part(m, 'Running')).toBeDefined())
    expect(service.server.requests('GET /api/v1/sequence/run').length).toBe(lists + 1)
    // The status listing the same job again asks no more.
    await vi.advanceTimersByTimeAsync(EVERY * 3)
    expect(service.server.requests('GET /api/v1/sequence/run').length).toBe(lists + 1)
    run.end('completed', doneJob())
    service.holds(DONE_DATASET)
    await polled()
    await until(() => expect(part(m, 'Sequence ended')).toBeDefined())
    // Its job still listed, as it is while it finishes: it was seen, and isn't picked up again.
    await vi.advanceTimersByTimeAsync(EVERY * 3)
    expect(service.server.requests('GET /api/v1/sequence/run').length).toBe(lists + 1)
  })

  it('is picked up queued behind the run the tab follows, once that has ended and the tab is set up again', async () => {
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    await say(service, run, DONE.log.slice(0, 3))
    const lists = service.server.requests('GET /api/v1/sequence/run').length
    // Another begun while the first runs: its job waits its turn for the instrument.
    const queued = await service.startElsewhere()
    service.say(queued, CANCELLED.log.slice(0, 1))
    service.statusAt('2027-01-01T08:40:41Z', {
      jobs: [sequenceJob(DONE.job, DONE.jobStarted), sequenceJob(CANCELLED.job, null)],
    })
    await vi.advanceTimersByTimeAsync(EVERY * 2)
    service.holds(DONE_DATASET)
    run.end('completed', doneJob())
    await polled()
    await until(() => expect(part(m, 'Sequence ended')).toBeDefined())
    // Its turn come: the first's end stays until the tab is set up again.
    service.say(queued, CANCELLED.log.slice(1, 5))
    await vi.advanceTimersByTimeAsync(EVERY * 2)
    expect(part(m, 'Sequence ended')).toBeDefined()
    expect(service.server.requests('GET /api/v1/sequence/run')).toHaveLength(lists)
    // Set up again, it looks at once for a run going, before the status is read again.
    button('Set up another sequence').click()
    await vi.advanceTimersByTimeAsync(10)
    expect(service.server.requests('GET /api/v1/sequence/run')).toHaveLength(lists + 1)
    await until(() => expect(part(m, 'Running')).toBeDefined())
    await polled()
    await until(() => expect(fact(m, 'taken')).toBe('0 of 21'))
    expect(document.activeElement).toBe(m.find('#sequence-running'))
  })

  it('is picked up queued behind a run that stopped before its first frame, as the form shows again', async () => {
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    await say(service, run, CANCELLED.log.slice(0, 3))
    const queued = await service.startElsewhere()
    service.say(queued, DONE.log.slice(0, 1))
    service.statusAt('2027-01-01T08:41:27Z', {
      jobs: [sequenceJob(CANCELLED.job, CANCELLED.started), sequenceJob(DONE.job, null)],
    })
    await vi.advanceTimersByTimeAsync(EVERY * 2)
    // It failed with nothing kept, back to the form, the one behind it begun: that is followed.
    run.end('error', null, 'hardware: the camera stopped')
    service.say(queued, DONE.log.slice(1, 3))
    await polled()
    await until(() => expect(fact(m, 'taken')).toBe('0 of 3'))
    expect(part(m, 'Running')).toBeDefined()
  })

  it('is let be when it is listed as the tab starts its own', async () => {
    const service = new SequenceService()
    // The runs going listed only once the tab has started its own.
    let answer!: () => void
    const listed = new Promise<void>((resolve) => (answer = resolve))
    const list = service.server.routes.get('GET /api/v1/sequence/run')
    service.server.routes.set('GET /api/v1/sequence/run', async (request) => {
      await listed
      return typeof list === 'function' ? list(request) : json(list)
    })
    const elsewhere = await service.startElsewhere()
    service.say(elsewhere, DONE.log.slice(0, 3))
    const { m, start } = await ready(service)
    const run = await started(service, m, start)
    await say(service, run, CANCELLED.log.slice(0, 5))
    answer()
    await polled()
    await polled()
    expect(fact(m, 'taken')).toBe('0 of 21')
    expect(
      service.server.requests(`GET /api/v1/action_invocations/${elsewhere.record.id}`),
    ).toHaveLength(0)
  })

  it('is let go as the tab is left, and picked up as it is shown again', async () => {
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    await say(service, run, CANCELLED.log.slice(0, 3))
    m.unmount()
    mounted.splice(mounted.indexOf(m), 1)
    const polls = () =>
      service.server.requests(`GET /api/v1/action_invocations/${run.record.id}`).length
    const before = polls()
    await vi.advanceTimersByTimeAsync(LONGEST_POLL * 3)
    expect(polls()).toBe(before)
    expect(run.record.status).toBe('running')
    const again = open(service)
    await until(() => expect(part(again, 'Running')).toBeDefined())
    await polled()
    await until(() => expect(words(again.find('.doing'))).toBe('Point 0: focusing'))
  })
})

describe('a run that doesn’t start', () => {
  it('is refused while another job holds the instrument, saying which', async () => {
    const { service, m, start } = await ready()
    service.statusAt('2027-01-01T08:40:00Z', { holder: 'Z-stack' })
    start.focus()
    start.click()
    await until(() =>
      expect(notices(m)).toEqual([
        'Warning: The microscope is busy Z-stack holds the instrument: start the sequence once it has finished.',
      ]),
    )
    expect(service.sequences()).toHaveLength(0)
    expect(part(m, 'New sequence')).toBeDefined()
    expect(document.activeElement).toBe(start)
    // Dismissed, it is gone.
    button('Dismiss: The microscope is busy').click()
    await until(() => expect(notices(m)).toEqual([]))
  })

  it('isn’t refused while a move holds the instrument for a moment: its run waits its turn', async () => {
    // As Start pressed as a move ends, whose action holds the lock a moment longer (P4.10).
    const { service, m, start } = await ready()
    service.statusAt('2027-01-01T08:40:00Z', { moving: true })
    const run = await started(service, m, start)
    expect(run.record.status).toBe('running')
    expect(notices(m)).toEqual([])
  })

  it('says why the service refused it', async () => {
    const { service, m, start } = await ready()
    service.answer('sequence', 'run', () =>
      json(
        { detail: [{ loc: ['body', 'settings'], msg: 'Field required', type: 'missing' }] },
        422,
      ),
    )
    start.click()
    await until(() =>
      expect(notices(m)).toEqual(['Failed: The sequence didn’t start Settings: Field required.']),
    )
  })

  it('says why it failed before its first frame, beside the form', async () => {
    const { service, m, start } = await ready()
    const run = await started(service, m, start)
    await say(service, run, CANCELLED.log.slice(0, 2))
    run.end(
      'error',
      null,
      'invalid_argument: interval_s and duration_s: 1209601 points, more than the 100000 a sequence takes: make the interval longer or the duration shorter',
    )
    await polled()
    await until(() => expect(part(m, 'New sequence')).toBeDefined())
    expect(notices(m)).toEqual([
      'Failed: The sequence failed Interval_s and duration_s: 1209601 points, more than the 100000 a sequence takes: make the interval longer or the duration shorter.',
    ])
    expect(document.activeElement).toBe(m.find('#sequence-new'))
    // Its job still listed while it finishes: it is looked for once, not at each reading.
    const lists = service.server.requests('GET /api/v1/sequence/run').length
    service.statusAt('2027-01-01T08:41:27Z', {
      jobs: [sequenceJob(CANCELLED.job, CANCELLED.started)],
    })
    await vi.advanceTimersByTimeAsync(EVERY * 3)
    expect(service.server.requests('GET /api/v1/sequence/run')).toHaveLength(lists + 1)
  })
})
