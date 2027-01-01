// The service's answers fixed for the Sequence tab's looks (P4.08): two runs of the `sequence`
// workflow on the simulators, as the server said them (docs/notes/P4.08.md, "Hand checks"), the
// one going and the other ended, their datasets as the Gallery says them, and a picture for their
// frames' previews. A look is taken of what holds still: a run's lines, times and frames change
// from one run to the next, so the page is given these in place of a run's own (page.route), as
// the About tab's looks are given its host.
import type { Page, Route } from '@playwright/test'
import { API_PREFIX } from '../../api/service.js'

/** A line of an invocation's log: its message, at its time on 1 January 2027, in UTC. */
type Line = readonly [string, string]

/** `lines` as an invocation's log has them. */
const logOf = (lines: readonly Line[]) =>
  lines.map(([message, time]) => ({
    message,
    levelname: 'INFO',
    levelno: 20,
    lineno: 0,
    filename: '',
    created: `2027-01-01T${time}Z`,
  }))

/** An invocation's record, as teta-wot serves it, with its `log` and, once it has ended, `output`. */
function recordOf(
  id: string,
  action: string,
  status: 'running' | 'completed',
  lines: readonly Line[],
  output: unknown = null,
) {
  const href = `${API_PREFIX}/action_invocations/${id}`
  return {
    status,
    id,
    action: `${API_PREFIX}/${action}`,
    href,
    timeStarted: '2027-01-01T08:41:26.444000',
    timeRequested: '2027-01-01T08:41:26.440000',
    timeCompleted: status === 'completed' ? '2027-01-01T08:41:28.000000' : null,
    links: [
      { href, type: null, rel: 'self', anchor: null },
      { href: `${href}/output`, type: null, rel: 'output', anchor: null },
    ],
    input: { project: null, settings: {}, title: null, owner: null },
    output,
    log: logOf(lines),
    error: null,
  }
}

/** A sequence's dataset, as far as its looks show it. */
interface Parts {
  readonly id: string
  readonly name: string
  readonly state: 'writing' | 'complete'
  readonly frames: number
  readonly points: number
  readonly interval_s: number
  readonly started: string
  readonly finished: string | null
}

/** A sequence's dataset as the Gallery's `details` give it (P1.19). */
function detailsOf(parts: Parts) {
  const at = `${API_PREFIX}/captures/${parts.id}`
  const downloads = [
    { label: 'Everything (ZIP)', file: { of: 'archive' }, secondary: false },
    { label: 'Metadata (JSON)', file: { of: 'metadata' }, secondary: true },
  ]
  return {
    entry: {
      card: {
        dataset: parts.id,
        card_type: 'tetera.sequence',
        name: parts.name,
        kind: 'sequence',
        state: parts.state,
        created: parts.started,
        thumbnail: null,
        fields: [],
        actions: [],
        downloads,
        viewer: { type: 'frames' },
        messages: [],
      },
      frames: parts.frames,
      planned: parts.points,
      links: {
        thumbnail: null,
        downloads: [`${at}/zip`, `${at}/metadata`],
        viewer: `${at}/frames/{index}/preview`,
        delete: at,
      },
    },
    dataset: {
      id: parts.id,
      project: '01a2d068-8353-77eb-8f42-672d0066e471',
      name: parts.name,
      kind: 'sequence',
      state: parts.state,
      reason: null,
      created: parts.started,
      finished: parts.finished,
      frames: parts.frames,
      planned: parts.points,
      artifacts: 0,
      bytes: 0,
      workflow: 'sequence',
    },
    spec: {
      name: parts.name,
      kind: 'sequence',
      planned: parts.points,
      workflow: 'sequence',
      metadata: {
        settings: { interval_s: parts.interval_s, name: parts.name },
        points: parts.points,
        interval_ms: parts.interval_s * 1_000,
        last_ms: (parts.points - 1) * parts.interval_s * 1_000,
        started: parts.started,
      },
    },
    artifacts: [],
  }
}

/** Frame `index` of dataset `id`, at point `index`, `elapsed` ms into its sequence. */
const frameOf = (id: string, index: number, elapsed: number) => ({
  frame: { index, meta: {}, record: { place: { point: { index, elapsed } } } },
  raw: `${API_PREFIX}/captures/${id}/frames/${index}`,
  preview: `${API_PREFIX}/captures/${id}/frames/${index}/preview`,
})

/** A run as the page is given it: its record, its dataset's details, and its frames. */
export interface Fixed {
  readonly record: ReturnType<typeof recordOf>
  readonly details: ReturnType<typeof detailsOf>
  readonly frames: readonly ReturnType<typeof frameOf>[]
  /** The time the page's clock is held at, for the times it says. */
  readonly now: Date
}

/** A run going: its first point's frame taken after its autofocus, its second's autofocus under way. */
export const GOING: Fixed = (() => {
  const id = '01a2d069-ae2a-724a-8e39-bdef9af47b2a'
  const started = '2027-01-01T08:41:26.5061195Z'
  const lines: Line[] = [
    [
      '`sequence` is queued as job 01a2d069-38ab-77ed-9f61-f788a7d4bdfb: Sequence',
      '08:41:26.444412',
    ],
    ['job 01a2d069-38ab-77ed-9f61-f788a7d4bdfb started', '08:41:26.506848'],
    ['0%, focusing, 0 of 21: Point 0: focusing', '08:41:26.507007'],
    ['0%: Sweeping up through the range', '08:41:29.350200'],
    ['55%: Sweeping finely about 0.0 µm', '08:41:39.275178'],
    ['95%: To the focus, 0.12 µm', '08:41:55.251346'],
    ['0%, capturing, 0 of 21: Point 0: taking its frame', '08:41:55.372034'],
    [`it made dataset ${id}`, '08:41:56.540982'],
    ['5%, focusing, 1 of 21: Point 1: focusing', '08:41:56.541053'],
    ['it attached artifact 01a2d069-afcc-756c-a14f-bdcfb62f0209', '08:41:57.038341'],
    ['it attached artifact 01a2d069-b009-77d6-a6a2-28e4b7e2ea5a', '08:41:57.038402'],
    ['0%: Sweeping up through the range', '08:41:59.227006'],
    ['55%: Sweeping finely about 0.5 µm', '08:42:09.315643'],
  ]
  return {
    record: recordOf('71ab6478-4ad1-484e-93c2-b3b1dfcdacc1', 'sequence/run', 'running', lines),
    details: detailsOf({
      id,
      name: 'check-cancel',
      state: 'writing',
      frames: 1,
      points: 21,
      interval_s: 30,
      started,
      finished: null,
    }),
    frames: [frameOf(id, 0, 28_866)],
    now: new Date(Date.parse(started) + 45_000),
  }
})()

/** A run ended: its three points taken, a second apart. */
export const DONE: Fixed = (() => {
  const id = '01a2d068-860e-7307-9efa-dde474b5027f'
  const job = '01a2d068-8357-7127-8c8d-7f523de799f4'
  const started = '2027-01-01T08:40:40.1020125Z'
  const lines: Line[] = [
    [`\`sequence\` is queued as job ${job}: Sequence`, '08:40:40.024359'],
    [`job ${job} started`, '08:40:40.101999'],
    ['0%, capturing, 0 of 3: Point 0: taking its frame', '08:40:40.102586'],
    [`it made dataset ${id}`, '08:40:40.780329'],
    ['33%, waiting, 1 of 3: Waiting for point 1, at 1 s', '08:40:40.780370'],
    ['33%, capturing, 1 of 3: Point 1: taking its frame', '08:40:41.103347'],
    ['it attached artifact 01a2d068-87e7-75e4-9ff6-0cee37edcccd', '08:40:41.264486'],
    ['it attached artifact 01a2d068-8830-7436-995b-ca72b9a7e6b6', '08:40:41.276979'],
    ['67%, waiting, 2 of 3: Waiting for point 2, at 2 s', '08:40:41.982019'],
    ['67%, capturing, 2 of 3: Point 2: taking its frame', '08:40:42.149247'],
    ['it attached artifact 01a2d068-8c9f-75b6-84ea-6bd92956b6d8', '08:40:42.438127'],
    ['it attached artifact 01a2d068-8f42-74f6-80b6-7102d6d67130', '08:40:43.168013'],
    ['it attached artifact 01a2d068-8fa2-767f-97a2-a4df6e37063c', '08:40:43.172328'],
  ]
  const output = {
    id: job,
    spec: { kind: 'sequence', title: 'Sequence', owner: 'app', lock: 'exclusive' },
    state: 'succeeded',
    progress: {
      fraction: 1,
      message: 'Point 2: taking its frame',
      phase: 'capturing',
      items: { done: 2, total: 3 },
    },
    result: {
      datasets: [id],
      artifacts: [],
      summary: 'Took 3 frames of its 3 points in 3.1 s, skipping none',
      output: {
        dataset: id,
        frames: 3,
        points: 3,
        skipped: [],
        autofocus_failed: [],
        ran_ms: 3068.0733,
        downloads: [],
      },
    },
    submitted: '2027-01-01T08:40:40.0235016Z',
    started: '2027-01-01T08:40:40.100928Z',
    ended: '2027-01-01T08:40:43.1807202Z',
  }
  return {
    record: recordOf(
      '6de42281-cd70-4568-b07d-d639910b9000',
      'sequence/run',
      'completed',
      lines,
      output,
    ),
    details: detailsOf({
      id,
      name: 'check',
      state: 'complete',
      frames: 3,
      points: 3,
      interval_s: 1,
      started,
      finished: '2027-01-01T08:40:43.1722222Z',
    }),
    frames: [frameOf(id, 1, 1_001), frameOf(id, 2, 2_047)],
    now: new Date('2027-01-01T08:40:44Z'),
  }
})()

/**
 * The picture each frame's preview is given: a slide's grey field with two cells, drawn at the
 * frame's 4:3, the same from one run to the next.
 */
const PREVIEW = `<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600" viewBox="0 0 800 600">
<rect width="800" height="600" fill="#8a8f96"/>
<circle cx="300" cy="260" r="90" fill="#6b7078" stroke="#4d5158" stroke-width="6"/>
<circle cx="520" cy="360" r="60" fill="#757a82" stroke="#4d5158" stroke-width="6"/>
</svg>`

/** An invocation of the Gallery's `name`, ended at once with `output`. */
const answered = (name: string, n: number, output: unknown) =>
  recordOf(
    `01a2d070-0000-7000-8000-${String(n).padStart(12, '0')}`,
    `gallery/${name}`,
    'completed',
    [],
    output,
  )

/**
 * The page given `run` in place of the service's: the run Start begins, its invocation as it is
 * read, the Gallery's details and frames of its dataset, and its frames' previews; and its clock
 * held at the run's `now`. Everything else is the service's own.
 */
export async function given(page: Page, run: Fixed): Promise<void> {
  await page.clock.setFixedTime(run.now)
  let asked = 0
  const fulfil = (route: Route, record: unknown) => route.fulfill({ status: 201, json: record })
  await page.route(`**${API_PREFIX}/sequence/run`, (route) =>
    route.request().method() === 'POST' ? fulfil(route, run.record) : route.continue(),
  )
  await page.route(`**${API_PREFIX}/action_invocations/${run.record.id}`, (route) =>
    route.request().method() === 'GET' ? route.fulfill({ json: run.record }) : route.continue(),
  )
  await page.route(`**${API_PREFIX}/gallery/details`, (route) =>
    fulfil(route, answered('details', (asked += 1), run.details)),
  )
  await page.route(`**${API_PREFIX}/gallery/frames`, (route) =>
    fulfil(route, answered('frames', (asked += 1), run.frames)),
  )
  await page.route(`**${API_PREFIX}/captures/*/frames/*/preview`, (route) =>
    route.fulfill({ contentType: 'image/svg+xml', body: PREVIEW }),
  )
}
