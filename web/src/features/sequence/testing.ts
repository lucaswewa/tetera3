// The Sequence tab in a unit test (P4.08): the fake service of P1.12's panels' tests
// (src/server-ui/testing.ts), with the Things the tab uses as the server serves them: the
// `sequence` workflow, its settings and their panel as P4.06 serves them, and its runs, which a
// test tells lines and ends, listed while they go; the Gallery's details and frames of the
// datasets a test puts there, answered at once, and its changes, which a test tells; and the
// instrument's status, its lock free and its clock where a test puts it. The lines, the jobs and
// the datasets of two runs on the simulators, one that took its three points and one cancelled
// after nine of its twenty-one, are as the server said them (the notes, "Hand checks").
import {
  ROOT,
  invocationRecord,
  json,
  type FakeEventStream,
  type Received,
} from '../../api/testing'
import { Service, type Run, type ServedThing } from '../../server-ui/testing'
import type { Details, FrameItem } from '../gallery'
import type { LogLine, SequenceJob } from './sequence'

/** The `sequence` workflow's panel, as P4.06 serves it. */
export const SEQUENCE_PANEL = {
  elements: [
    {
      kind: 'number',
      property: 'interval_s',
      label: 'Interval',
      help: 'The time from one frame to the next',
      unit: 's',
      min: 0.5,
      max: 86_400,
      step: 0.5,
    },
    {
      kind: 'number',
      property: 'duration_s',
      label: 'Duration',
      help: 'How long it runs: a frame at its start, then one each interval within it',
      min: 0,
      max: 604_800,
      step: 1,
      input: 'duration_hms',
    },
    { kind: 'toggle', property: 'autofocus', label: 'Autofocus before each frame' },
    {
      kind: 'number',
      property: 'autofocus_range_um',
      label: 'Autofocus range',
      help: 'How far each autofocus searches, centred on where the stage is',
      unit: 'µm',
      min: 0.1,
      max: 2_000,
      step: 1,
      when: { equals: { property: 'autofocus', value: true } },
    },
    { kind: 'text', property: 'name', label: 'Name', max_length: 64 },
    { kind: 'button', action: 'run', label: 'Start the sequence' },
  ],
}

/** The settings as P4.06 keeps them at first: a frame every 30 s for 10 minutes. */
export const DEFAULTS = {
  interval_s: 30,
  duration_s: 600,
  autofocus: false,
  autofocus_range_um: 120,
  name: '',
}

/** The run that took its three points, a frame a second for 2 s, named `check`. */
export const DONE = {
  invocation: '6de42281-cd70-4568-b07d-d639910b9000',
  job: '01a2d068-8357-7127-8c8d-7f523de799f4',
  dataset: '01a2d068-860e-7307-9efa-dde474b5027f',
  /** When its job started, and its sequence, by the service's clock. */
  jobStarted: '2027-01-01T08:40:40.100928Z',
  started: '2027-01-01T08:40:40.1020125Z',
  log: [
    [
      '`sequence` is queued as job 01a2d068-8357-7127-8c8d-7f523de799f4: Sequence',
      '08:40:40.024359',
    ],
    ['job 01a2d068-8357-7127-8c8d-7f523de799f4 started', '08:40:40.101999'],
    ['0%, capturing, 0 of 3: Point 0: taking its frame', '08:40:40.102586'],
    ['it made dataset 01a2d068-860e-7307-9efa-dde474b5027f', '08:40:40.780329'],
    ['33%, waiting, 1 of 3: Waiting for point 1, at 1 s', '08:40:40.780370'],
    ['33%, capturing, 1 of 3: Point 1: taking its frame', '08:40:41.103347'],
    ['it attached artifact 01a2d068-87e7-75e4-9ff6-0cee37edcccd', '08:40:41.264486'],
    ['it attached artifact 01a2d068-8830-7436-995b-ca72b9a7e6b6', '08:40:41.276979'],
    ['67%, waiting, 2 of 3: Waiting for point 2, at 2 s', '08:40:41.982019'],
    ['67%, capturing, 2 of 3: Point 2: taking its frame', '08:40:42.149247'],
    ['it attached artifact 01a2d068-8c9f-75b6-84ea-6bd92956b6d8', '08:40:42.438127'],
    ['it attached artifact 01a2d068-8f42-74f6-80b6-7102d6d67130', '08:40:43.168013'],
    ['it attached artifact 01a2d068-8fa2-767f-97a2-a4df6e37063c', '08:40:43.172328'],
  ] as const,
}

/** The run cancelled after nine of its twenty-one points, autofocused over 60 µm, named `check-cancel`. */
export const CANCELLED = {
  invocation: '71ab6478-4ad1-484e-93c2-b3b1dfcdacc1',
  job: '01a2d069-38ab-77ed-9f61-f788a7d4bdfb',
  dataset: '01a2d069-ae2a-724a-8e39-bdef9af47b2a',
  started: '2027-01-01T08:41:26.5061195Z',
  /** Its first lines: the first point's autofocus, its frame, and the second's autofocus. */
  log: [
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
    ['it made dataset 01a2d069-ae2a-724a-8e39-bdef9af47b2a', '08:41:56.540982'],
    ['5%, focusing, 1 of 21: Point 1: focusing', '08:41:56.541053'],
    ['it attached artifact 01a2d069-afcc-756c-a14f-bdcfb62f0209', '08:41:57.038341'],
    ['it attached artifact 01a2d069-b009-77d6-a6a2-28e4b7e2ea5a', '08:41:57.038402'],
    ['0%: Sweeping up through the range', '08:41:59.227006'],
    ['55%: Sweeping finely about 0.5 µm', '08:42:09.315643'],
  ] as const,
  /** Its last lines: the ninth point's frame, the wait for the tenth, and its cancel. */
  end: [
    ['38%, capturing, 8 of 21: Point 8: taking its frame', '08:45:33.196561'],
    ['43%, waiting, 9 of 21: Waiting for point 9, at 4 min 30 s', '08:45:33.525870'],
    ['it attached artifact 01a2d06c-ff35-7703-8aee-4cb4677ba6ff', '08:45:33.920611'],
    ['job 01a2d069-38ab-77ed-9f61-f788a7d4bdfb was asked to stop', '08:45:50.897819'],
    [
      "job 01a2d069-38ab-77ed-9f61-f788a7d4bdfb is stopping: cancelled by its run's invocation 71ab6478-4ad1-484e-93c2-b3b1dfcdacc1",
      '08:45:50.897878',
    ],
    ['it attached artifact 01a2d06d-41b2-77fa-897d-169d3bbf92e7', '08:45:50.901821'],
    ['Invocation 71ab6478-4ad1-484e-93c2-b3b1dfcdacc1 was cancelled.', '08:45:50.918593'],
  ] as const,
  /** Its dataset's reason, once it stopped. */
  reason:
    "cancelled by its run's invocation 71ab6478-4ad1-484e-93c2-b3b1dfcdacc1: the sequence kept 9 frames of its 21 points, skipping none, and ran 4 min 24 s",
}

/**
 * A run of two points a second apart, each autofocused over 20 µm first, named `check-span`, as
 * the server said it once a job's thread logged in its invocation's span (P4.08's notes): its
 * lines have the workflow's own, its plan, its point taken, its skip and its tally, and its
 * autofocus's, each with the names the server's log gives them; its plan came before its start.
 */
export const FOCUSED = {
  invocation: '7ab36634-770d-4838-a1a3-dffc75751938',
  job: '01a2d0cf-7fcc-7044-b1cd-56eb4c68ca85',
  dataset: '01a2d0cf-b1c6-7068-9b46-ad3a9cb98a6c',
  log: [
    [
      '`sequence` is queued as job 01a2d0cf-7fcc-7044-b1cd-56eb4c68ca85: Sequence',
      '10:33:09.325284',
    ],
    [
      'A sequence of 2 points, every 1 s for 1 s, autofocused before each over 20 µm job=01a2d0cf-7fcc-7044-b1cd-56eb4c68ca85 workflow=sequence',
      '10:33:09.411367',
    ],
    ['job 01a2d0cf-7fcc-7044-b1cd-56eb4c68ca85 started', '10:33:09.411446'],
    ['0%, focusing, 0 of 2: Point 0: focusing', '10:33:09.411684'],
    ['0%: Sweeping up through the range', '10:33:11.146804'],
    ['55%: Sweeping finely about 0.2 µm', '10:33:13.785488'],
    ['95%: To the focus, -0.00 µm', '10:33:21.001204'],
    [
      'autofocus sweeping from 0.00 µm by the normalised variance: 3 coarse and 12 fine frames, rising 25.5 %; in focus at -0.00 µm job=01a2d0cf-7fcc-7044-b1cd-56eb4c68ca85 workflow=autofocus',
      '10:33:21.125541',
    ],
    ['0%, capturing, 0 of 2: Point 0: taking its frame', '10:33:21.125805'],
    [
      'Point 0 taken 12.1 s after its time, focused at z = -0.00 µm job=01a2d0cf-7fcc-7044-b1cd-56eb4c68ca85 workflow=sequence',
      '10:33:22.134235',
    ],
    [
      'Skipped point 1: its interval passed while the work before it ran job=01a2d0cf-7fcc-7044-b1cd-56eb4c68ca85 workflow=sequence',
      '10:33:22.134285',
    ],
    ['it made dataset 01a2d0cf-b1c6-7068-9b46-ad3a9cb98a6c', '10:33:22.144860'],
    ['it attached artifact 01a2d0cf-b359-712c-9dc8-a378cc196fd8', '10:33:22.578694'],
    ['it attached artifact 01a2d0cf-b392-73b4-9379-31ad4d1dc04c', '10:33:22.583395'],
    ['it attached artifact 01a2d0cf-b398-76f7-968d-060019b0d1d7', '10:33:22.587960'],
    [
      'Took 1 frame of its 2 points in 13.2 s, skipping point 1 job=01a2d0cf-7fcc-7044-b1cd-56eb4c68ca85 workflow=sequence',
      '10:33:22.599892',
    ],
  ] as const,
}

/** `lines`, each a message and its time on 1 January 2027 in UTC, as a log's entries. */
export function logOf(lines: readonly (readonly [string, string])[]): LogLine[] {
  return lines.map(([message, time]) => ({
    message,
    levelname: 'INFO',
    levelno: 20,
    lineno: 0,
    filename: '',
    created: `2027-01-01T${time}Z`,
  }))
}

/** The job of the run that took its three points, as `run` ended with it. */
export function doneJob(): SequenceJob {
  return {
    id: DONE.job,
    spec: { kind: 'sequence', title: 'Sequence', owner: 'app', lock: 'exclusive' },
    state: 'succeeded',
    progress: {
      fraction: 1,
      message: 'Point 2: taking its frame',
      phase: 'capturing',
      items: { done: 2, total: 3 },
    },
    result: {
      datasets: [DONE.dataset],
      artifacts: [],
      summary: 'Took 3 frames of its 3 points in 3.1 s, skipping none',
      output: {
        dataset: DONE.dataset,
        frames: 3,
        points: 3,
        skipped: [],
        autofocus_failed: [],
        ran_ms: 3068.0733,
        downloads: [
          { label: 'Everything (ZIP)', file: { of: 'archive' }, secondary: false },
          {
            label: "The sequence's record (JSON)",
            file: { of: 'artifact', name: 'sequence.json' },
            secondary: true,
          },
          { label: 'Metadata (JSON)', file: { of: 'metadata' }, secondary: true },
        ],
      },
    },
    submitted: '2027-01-01T08:40:40.0235016Z',
    started: DONE.jobStarted,
    ended: '2027-01-01T08:40:43.1807202Z',
  } as SequenceJob
}

/** What a sequence's dataset is, for `details`. */
export interface DatasetParts {
  readonly id: string
  readonly name: string
  readonly state: 'writing' | 'complete' | 'incomplete'
  readonly frames: number
  readonly points: number
  readonly interval_s: number
  readonly duration_s: number
  readonly started: string
  readonly reason?: string | null
  readonly finished?: string | null
}

/** The run that took its three points' dataset, as it ended. */
export const DONE_DATASET: DatasetParts = {
  id: DONE.dataset,
  name: 'check',
  state: 'complete',
  frames: 3,
  points: 3,
  interval_s: 1,
  duration_s: 2,
  started: DONE.started,
  finished: '2027-01-01T08:40:43.1722222Z',
}

/** The cancelled run's dataset, as it stopped. */
export const CANCELLED_DATASET: DatasetParts = {
  id: CANCELLED.dataset,
  name: 'check-cancel',
  state: 'incomplete',
  frames: 9,
  points: 21,
  interval_s: 30,
  duration_s: 600,
  started: CANCELLED.started,
  reason: CANCELLED.reason,
  finished: '2027-01-01T08:45:50.9016769Z',
}

/** A sequence's dataset as the Gallery's details give it (P1.19), as the server gave its own. */
export function detailsOf(parts: DatasetParts): Details {
  const at = `/api/v1/captures/${parts.id}`
  const created = parts.started
  return {
    entry: {
      card: {
        dataset: parts.id,
        card_type: 'tetera.sequence',
        name: parts.name,
        kind: 'sequence',
        state: parts.state,
        created,
        fields: [
          { label: 'Frames', value: { type: 'text', value: `${parts.frames} of ${parts.points}` } },
          { label: 'Size', value: { type: 'text', value: '1600 × 1200 px' } },
        ],
        actions: [],
        downloads: [
          { label: 'Everything (ZIP)', file: { of: 'archive' }, secondary: false },
          {
            label: "The sequence's record (JSON)",
            file: { of: 'artifact', name: 'sequence.json' },
            secondary: true,
          },
          { label: 'Metadata (JSON)', file: { of: 'metadata' }, secondary: true },
        ],
        viewer: { type: 'frames' },
        messages: [],
      },
      frames: parts.frames,
      planned: parts.points,
      links: {
        thumbnail: `${at}/thumbnail`,
        downloads: [`${at}/zip`, `${at}/artifacts/sequence.json`, `${at}/metadata`],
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
      reason: parts.reason ?? null,
      created,
      finished: parts.finished ?? null,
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
        settings: {
          interval_s: parts.interval_s,
          duration_s: parts.duration_s,
          autofocus: false,
          autofocus_range_um: 120,
          name: parts.name,
        },
        points: parts.points,
        interval_ms: parts.interval_s * 1_000,
        last_ms: (parts.points - 1) * parts.interval_s * 1_000,
        started: parts.started,
      },
    },
    artifacts: [],
  } as unknown as Details
}

/** Frame `index` of dataset `id`, at point `point`, `elapsed` ms in, with its preview unless told. */
export function frameOf(
  id: string,
  index: number,
  { point = index, elapsed = index * 1_000, preview = true } = {},
): FrameItem {
  const at = `/api/v1/captures/${id}/frames/${index}`
  return {
    frame: { index, meta: {}, record: { place: { point: { index: point, elapsed } } } },
    raw: at,
    preview: preview ? `${at}/preview` : null,
  } as unknown as FrameItem
}

/** The instrument's status at `at`, by the service's clock: its jobs, and its lock's holder, if any. */
export function statusAt(
  at: string,
  {
    jobs = [],
    holder,
    moving = false,
  }: {
    jobs?: readonly unknown[]
    /** The title of the job that holds the lock. */
    holder?: string
    /** A move holds the lock, as the stage's `move_absolute` claims it, outside any job. */
    moving?: boolean
  } = {},
): unknown {
  const claim = moving
    ? {
        work: { type: 'action', id: '5f0c1a9e-1d2b-4c3d-8e4f-000000000001' },
        kind: 'stage.move_absolute',
        title: 'Moving the stage',
        owner: 'app',
      }
    : holder === undefined
      ? undefined
      : {
          work: { type: 'job', id: '01940000-0000-7000-8000-000000000009' },
          kind: 'z_stack',
          title: holder,
          owner: 'app',
        }
  return {
    level: 'healthy',
    at,
    devices: [],
    jobs,
    lock:
      claim === undefined
        ? { holder: null, waiting: [] }
        : { holder: { claim, since: { mono: 1, utc: at }, depth: 1 }, waiting: [] },
  }
}

/** A sequence's job as the status lists it, running since `started`. */
export function sequenceJob(id: string, started: string | null): unknown {
  return {
    id,
    kind: 'sequence',
    title: 'Sequence',
    owner: 'app',
    state: started === null ? 'queued' : 'running',
    submitted: started ?? '2027-01-01T08:40:40Z',
    started,
  }
}

const object = { type: 'object' } as const

function things(): Record<string, ServedThing> {
  return {
    sequence: {
      title: 'Sequence',
      properties: {
        interval_s: { type: 'number' },
        duration_s: { type: 'number' },
        autofocus: { type: 'boolean' },
        autofocus_range_um: { type: 'number' },
        name: { type: 'string' },
        settings_ui: { ...object, readOnly: true },
      },
      actions: { run: { input: object, output: object } },
      values: { ...DEFAULTS, settings_ui: SEQUENCE_PANEL },
    },
    gallery: {
      title: 'Gallery',
      actions: {
        details: { input: object, output: object },
        frames: { input: object, output: object },
      },
      events: { changed: { data: object } },
    },
    status: {
      title: 'Status',
      properties: { status: { ...object, readOnly: true } },
      values: { status: statusAt('2027-01-01T08:40:00Z') },
    },
  }
}

/** The fake service, as the Sequence tab's tests drive it. */
export class SequenceService extends Service {
  /** What the Gallery's details say, by dataset. */
  readonly described = new Map<string, Details>()
  /** The frames the Gallery has, by dataset. */
  readonly framesOf = new Map<string, FrameItem[]>()
  /** The gallery's streams of events the page opened, in order. */
  readonly #events: FakeEventStream[] = []
  #answered = 0

  constructor() {
    super(things())
    this.server.routes.set('GET /api/v1/gallery/events', (request: Received) => {
      const stream = this.server.eventStream(request)
      this.#events.push(stream)
      return stream.response
    })
    // Its runs going, as teta-wot lists an action's invocations.
    this.server.routes.set('GET /api/v1/sequence/run', () =>
      json(
        this.sequences()
          .map((run) => run.record)
          .filter((record) => record.status === 'pending' || record.status === 'running'),
      ),
    )
    this.answer('gallery', 'details', () => {
      const { dataset } = this.#asked('details') as { dataset?: string }
      const found = dataset === undefined ? undefined : this.described.get(dataset)
      if (found === undefined) return json({ detail: `There is no dataset ${dataset}.` }, 404)
      return this.#ended('details', found)
    })
    this.answer('gallery', 'frames', () => {
      const {
        dataset,
        from = 0,
        count = 0,
      } = this.#asked('frames') as {
        dataset?: string
        from?: number
        count?: number
      }
      const all = (dataset === undefined ? undefined : this.framesOf.get(dataset)) ?? []
      return this.#ended('frames', all.slice(from, from + count))
    })
  }

  /** The input of the last request to run the Gallery's `action`. */
  #asked(action: string): unknown {
    const asked = this.server.requests(`POST /api/v1/gallery/${action}`).at(-1)
    return JSON.parse(asked?.body ?? '{}')
  }

  /** An invocation of the Gallery's `action` that has ended, with `output`, as its answer. */
  #ended(action: string, output: unknown): Response {
    this.#answered += 1
    const id = `${action}-${this.#answered}`
    return json(
      invocationRecord(id, 'completed', { thing: 'gallery', actionName: action, output }),
      201,
    )
  }

  /** The sequence's runs, in order. */
  sequences(): Run[] {
    return this.runs.filter((run) => run.thing === 'sequence' && run.action === 'run')
  }

  /** The last run of the sequence; throws if none has been asked for. */
  lastRun(): Run {
    const run = this.sequences().at(-1)
    if (run === undefined) throw new Error('no sequence was run')
    return run
  }

  /** `lines` said in `run`'s log, after those it has. */
  say(run: Run, lines: readonly (readonly [string, string])[]): void {
    run.record = { ...run.record, log: [...run.record.log, ...logOf(lines)] }
  }

  /** A run started as a script would start one, through the API, rather than by the tab. */
  async startElsewhere(): Promise<Run> {
    const answer = await this.server.fetch(`${ROOT}sequence/run`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ settings: {} }),
    })
    if (answer.status !== 201) throw new Error(`the run wasn't started: ${answer.status}`)
    return this.lastRun()
  }

  /** The dataset `parts` describe, in the Gallery, with its frames, each with its preview. */
  holds(parts: DatasetParts, frames = parts.frames): void {
    this.described.set(parts.id, detailsOf({ ...parts, frames }))
    this.framesOf.set(
      parts.id,
      Array.from({ length: frames }, (_, i) =>
        frameOf(parts.id, i, { elapsed: i * parts.interval_s * 1_000 }),
      ),
    )
  }

  /** The Gallery tells of a change to dataset `id`, on its streams of events open. */
  changed(id: string, what: 'created' | 'updated' | 'finished' = 'updated'): void {
    const change = {
      what,
      project: '01a2d068-8353-77eb-8f42-672d0066e471',
      dataset: id,
      kind: 'sequence',
    }
    for (const stream of this.#events) if (stream.open) stream.send(change, 'changed')
  }

  /** Whether a stream of the Gallery's events is open. */
  get followsGallery(): boolean {
    return this.#events.some((stream) => stream.open)
  }

  /** The instrument's status at `at`, with `parts`' jobs and holder, as the service says it. */
  statusAt(at: string, parts: Parameters<typeof statusAt>[1] = {}): void {
    this.tell('status', 'status', statusAt(at, parts))
  }

  /** The values written to the sequence's `property`, in order. */
  written(property: string): unknown[] {
    return this.writes('sequence', property)
  }
}
