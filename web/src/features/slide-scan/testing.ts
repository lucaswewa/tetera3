// The Slide Scan tab in a unit test (P4.07): the fake service of P1.12's panels' tests
// (src/server-ui/testing.ts), with the Things the tab uses as the server serves them: the
// `extensions` Thing's `workflows`; the snake scan, the histo scan, the Z-stack and the samples'
// spiral scan, their settings and their panels as the server serves them (in part), and their runs,
// which a test tells lines and ends, listed while they go; the Gallery's details of the datasets a
// test puts there, and its changes, which a test tells; each scan's live mosaic, 404 until a test
// draws one; and the instrument's status, its lock free unless a test holds it. The lines, the
// jobs, the outlines and the datasets of four runs on the simulators, a 2 × 2 snake that stitched
// itself, one cancelled at its second site, a histo scan's first site and a Z-stack, are as the
// server said them (the notes, "Hand checks").
import {
  ROOT,
  invocationRecord,
  json,
  type FakeEventStream,
  type Received,
} from '../../api/testing'
import { Service, type Run, type ServedThing } from '../../server-ui/testing'
import type { Details } from '../gallery'
import type { LogLine, ScanJob } from './scan'

/** The blurbs of the scans the tab offers, as their descriptors say them. */
export const BLURBS: Readonly<Record<string, string>> = {
  histo_scan_workflow:
    'Scans a tissue section from where the stage is, spiralling out over the sample and passing glass by, taking a smart stack at each field of sample, and stitches it.',
  snake_workflow:
    'Scans a grid of fields from where the stage is, each row the other way from the last, taking a smart stack at each field, and stitches it.',
  positions_workflow:
    'Visits a list of named places in their order, taking a smart stack at each, and stitches them.',
  raster_workflow:
    'Scans a grid of fields from where the stage is, each row the same way, taking a smart stack at each field, and stitches it.',
  smart_stack: 'Climbs through z until a plane is in focus, and keeps the planes about it',
  z_stack: 'Takes planes a step apart through z into one stack',
  spiral_scan:
    'Takes frames along a spiral from where the stage is, into a scan, then goes back there.',
}

/** The workflows as the `extensions` Thing lists them on the server with the samples. */
export const WORKFLOWS = [
  ['autofocus', 'Autofocus', 'focus', 'tetera.wf-autofocus'],
  ['background_detection', 'Background detection', 'calibration', 'tetera.wf-calibration'],
  ['camera_stage_mapping', 'Camera–stage mapping', 'calibration', 'tetera.wf-calibration'],
  ['capture', 'Capture', 'capture', 'tetera.wf-capture'],
  ['histo_scan_workflow', 'Histo scan', 'scan', 'tetera.wf-scan'],
  ['positions_workflow', 'Scan of places', 'scan', 'tetera.wf-scan'],
  ['raster_workflow', 'Raster scan', 'scan', 'tetera.wf-scan'],
  ['sequence', 'Sequence', 'capture', 'tetera.wf-sequence'],
  ['smart_stack', 'Smart stack', 'scan', 'tetera.wf-autofocus'],
  ['snake_workflow', 'Snake scan', 'scan', 'tetera.wf-scan'],
  ['spiral_scan', 'Spiral scan', 'scan', 'org.tetera.samples.spiral-scan'],
  ['stitch', 'Stitch', 'process', 'tetera.stitch'],
  ['z_stack', 'Z-stack', 'scan', 'tetera.wf-autofocus'],
].map(([id, name, category, by]) => ({
  id,
  name,
  blurb: BLURBS[id ?? ''] ?? `What ${name} does.`,
  category,
  by,
}))

/** The snake scan's panel, as P4.02 serves it, in part. */
export const SNAKE_PANEL = {
  elements: [
    { kind: 'integer', property: 'columns', label: 'Columns', min: 1, max: 100000 },
    { kind: 'integer', property: 'rows', label: 'Rows', min: 1, max: 100000 },
    {
      kind: 'select',
      property: 'at_each_site',
      label: 'At each field',
      options: [
        { label: 'A smart stack', value: 'smart_stack' },
        { label: 'Autofocus, then a capture', value: 'autofocus' },
        { label: 'A capture where the stage is', value: 'capture' },
      ],
    },
    { kind: 'toggle', property: 'stitch_automatically', label: 'Stitch automatically' },
    {
      kind: 'group',
      title: 'More',
      fold: 'closed',
      elements: [{ kind: 'text', property: 'name', label: 'Name', max_length: 64 }],
    },
    { kind: 'button', action: 'run', label: 'Start the scan' },
  ],
}

/** The histo scan's panel, as P4.02 serves it, in part. */
export const HISTO_PANEL = {
  elements: [
    {
      kind: 'number',
      property: 'range_um',
      label: 'Range',
      unit: 'µm',
      min: 100,
      max: 100000,
      step: 100,
    },
    { kind: 'toggle', property: 'stitch_automatically', label: 'Stitch automatically' },
    { kind: 'button', action: 'run', label: 'Start the scan' },
  ],
}

/** The Z-stack's panel, as P3.03 serves it, in part: its own button's words. */
export const Z_STACK_PANEL = {
  elements: [
    { kind: 'integer', property: 'planes', label: 'Planes', min: 1, max: 1001 },
    { kind: 'button', action: 'run', label: 'Take a z-stack' },
  ],
}

/** The 2 × 2 snake that took its four sites and stitched itself. */
export const DONE = {
  job: '01a2d2a1-6483-7296-9828-f85ba0ba3f65',
  dataset: '01a2d2a1-8199-7181-a3a0-f2ed0d69d45c',
  stitched: '01a2d2a1-e73b-7516-b870-7292478cc1a7',
  /** Its first lines: its start, its first site, and its second's start. */
  log: [
    [
      '`snake_workflow` is queued as job 01a2d2a1-6483-7296-9828-f85ba0ba3f65: Snake scan',
      '19:02:02.116',
    ],
    ['job 01a2d2a1-6483-7296-9828-f85ba0ba3f65 started', '19:02:02.140191'],
    [
      'Began snake scan: a 2 × 2 snake, a smart stack at each site, from (0, 0, 0) µm, 4 sites planned job=01a2d2a1-6483-7296-9828-f85ba0ba3f65 workflow=snake_workflow',
      '19:02:02.146',
    ],
    ['0%, moving, 0 of 4: Site 1 of 4, at (0, 0) µm: 0 images taken', '19:02:02.146'],
    ['0%, imaging, 0 of 4: Site 1 of 4, at (0, 0) µm: 0 images taken', '19:02:02.276'],
    ['0%: Attempt 1: plane 1 at -18.0 µm', '19:02:02.309'],
    ['1%: Attempt 1: plane 2 at -16.0 µm', '19:02:02.802'],
  ] as const,
  /** Its first image, and its second site's start. */
  first: [
    ['17%: Attempt 1: plane 13 at 6.0 µm', '19:02:09.083'],
    ['it made dataset 01a2d2a1-8199-7181-a3a0-f2ed0d69d45c', '19:02:09.575'],
    ['it attached artifact 01a2d2a1-830e-7681-be2d-7ededf78dba5', '19:02:10.003'],
    [
      'Site 1 (column 1, row 1) at (0, 0) µm: in focus at 0.354 µm, 1 image job=01a2d2a1-6483-7296-9828-f85ba0ba3f65 workflow=snake_workflow',
      '19:02:10.009',
    ],
    ['25%, moving, 1 of 4: Site 2 of 4, at (249.579, 0.004) µm: 1 image taken', '19:02:10.010'],
    ['25%, imaging, 1 of 4: Site 2 of 4, at (249.579, 0.004) µm: 1 image taken', '19:02:10.131'],
    ['3%: Attempt 1: plane 3 at -13.7 µm', '19:02:11.375'],
  ] as const,
  /** Its last site, its way back, and its stitching. */
  end: [
    ['75%, imaging, 3 of 4: Site 4 of 4, at (-0.004, 188.924) µm: 3 images taken', '19:02:24.797'],
    ['15%: Attempt 1: plane 12 at 4.3 µm', '19:02:31.577'],
    [
      'Site 4 (column 1, row 2) at (-0.004, 188.924) µm: in focus at 0.018 µm, 1 image job=01a2d2a1-6483-7296-9828-f85ba0ba3f65 workflow=snake_workflow',
      '19:02:32.773',
    ],
    ['returning: Taking the stage back', '19:02:32.773'],
    [
      'The stage is back where the scan began, (0, 0, 0) µm job=01a2d2a1-6483-7296-9828-f85ba0ba3f65 workflow=snake_workflow',
      '19:02:32.919',
    ],
    [
      'The plan ended: every site was visited job=01a2d2a1-6483-7296-9828-f85ba0ba3f65 workflow=snake_workflow',
      '19:02:32.919',
    ],
    [
      'The scan finished, taking 4 images at 4 sites in 30.8 s job=01a2d2a1-6483-7296-9828-f85ba0ba3f65 workflow=snake_workflow',
      '19:02:32.919',
    ],
    ['stitching: Stitching the scan', '19:02:32.958'],
    ['10%, placing, 1 of 4: Placing 4 tiles', '19:02:33.382'],
    ['it made dataset 01a2d2a1-e73b-7516-b870-7292478cc1a7', '19:02:35.583'],
    ['42%, drawing: Drawing the mosaic: row 64 of 1988', '19:02:36.131'],
    ['100%, drawing: Drawing the mosaic: row 1988 of 1988', '19:02:38.485'],
    [
      'The scan was stitched: Stitched 4 tiles into 2640 × 1988 pixels, 129 pyramid tiles: 4 pairs used, 0 unsure, 0 missed, in 5.6 s job=01a2d2a1-6483-7296-9828-f85ba0ba3f65 workflow=snake_workflow',
      '19:02:38.595',
    ],
  ] as const,
  summary: 'Scanned 4 sites, taking 4 images in 30.8 s: every site was visited; stitched',
  stitchedSummary:
    'Stitched 4 tiles into 2640 × 1988 pixels, 129 pyramid tiles: 4 pairs used, 0 unsure, 0 missed, in 5.6 s',
}

/** The 2 × 2 snake cancelled as its second site's smart stack began. */
export const CANCELLED = {
  job: '01a2d2a2-d035-71dd-af38-3dbfc4cabf88',
  dataset: '01a2d2a2-f225-724a-91de-16a2bf594d3f',
  log: [
    [
      '`snake_workflow` is queued as job 01a2d2a2-d035-71dd-af38-3dbfc4cabf88: Snake scan',
      '19:03:35.221',
    ],
    ['job 01a2d2a2-d035-71dd-af38-3dbfc4cabf88 started', '19:03:35.277'],
    ['0%, imaging, 0 of 4: Site 1 of 4, at (0, 0) µm: 0 images taken', '19:03:35.387'],
    ['it made dataset 01a2d2a2-f225-724a-91de-16a2bf594d3f', '19:03:43.915'],
    ['25%, imaging, 1 of 4: Site 2 of 4, at (249.579, 0.004) µm: 1 image taken', '19:03:44.414'],
    ['0%: Attempt 1: plane 1 at -17.7 µm', '19:03:44.414'],
  ] as const,
  /** Its stop, as the cancel came. */
  end: [
    ['job 01a2d2a2-d035-71dd-af38-3dbfc4cabf88 was asked to stop', '19:03:44.497'],
    [
      "job 01a2d2a2-d035-71dd-af38-3dbfc4cabf88 is stopping: cancelled by its run's invocation 02826d4c-9520-4d53-b053-313e1a89fa77",
      '19:03:44.528',
    ],
    ['returning: Taking the stage back', '19:03:44.528'],
    [
      'The stage is back where the scan began, (0, 0, 0) µm job=01a2d2a2-d035-71dd-af38-3dbfc4cabf88 workflow=snake_workflow',
      '19:03:44.646',
    ],
    [
      "The scan was cancelled: at site 2 (column 2, row 1) at (249.579, 0.004) µm: cancelled by its run's invocation 02826d4c-9520-4d53-b053-313e1a89fa77; it took 1 image at 1 site in 9.4 s job=01a2d2a2-d035-71dd-af38-3dbfc4cabf88 workflow=snake_workflow",
      '19:03:44.646',
    ],
    ['it attached artifact 01a2d2a2-f506-73a9-a1a4-688a1ae263c4', '19:03:44.650'],
    ['Invocation 02826d4c-9520-4d53-b053-313e1a89fa77 was cancelled.', '19:03:44.671'],
  ] as const,
}

/** A histo scan's first two sites on the blobs, its spiral planning none. */
export const HISTO = [
  [
    '`histo_scan_workflow` is queued as job 01a2d2a3-7892-76c3-85ff-3da34e2e9145: Histo scan',
    '19:04:18.351',
  ],
  ['job 01a2d2a3-7892-76c3-85ff-3da34e2e9145 started', '19:04:18.352'],
  ['moving, 0 done: Site 1, at (0, 0) µm: 0 images taken', '19:04:18.992'],
  ['imaging, 0 done: Site 1, at (0, 0) µm: 0 images taken', '19:04:19.104'],
  ['it made dataset 01a2d2a3-9e24-7089-afaf-da9fffc8049f', '19:04:27.962'],
  ['imaging, 1 done: Site 2, at (0.004, -188.924) µm: 1 image taken', '19:04:28.437'],
  ['6%: Attempt 1: plane 5 at -9.7 µm', '19:04:31.805'],
] as const

/** A Z-stack of nine planes, 2 µm apart, about where the stage was. */
export const Z_STACK = {
  job: '01a2d2a3-e864-75c0-808a-6685c982018b',
  dataset: '01a2d2a3-ef24-7279-bf7c-281a38d27a97',
  log: [
    ['`z_stack` is queued as job 01a2d2a3-e864-75c0-808a-6685c982018b: Z-stack', '19:04:46.949'],
    ['job 01a2d2a3-e864-75c0-808a-6685c982018b started', '19:04:46.954'],
    ['0%, 0 of 9: Plane 1 of 9 at -8.00 µm', '19:04:46.955'],
    ['it made dataset 01a2d2a3-ef24-7279-bf7c-281a38d27a97', '19:04:48.710'],
    ['11%, 1 of 9: Plane 2 of 9 at -6.00 µm', '19:04:48.850'],
    ['22%, 2 of 9: Plane 3 of 9 at -4.00 µm', '19:04:50.151'],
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

/** The job of the snake that stitched itself, as `run` ended with it. */
export function doneJob(): ScanJob {
  return {
    id: DONE.job,
    spec: { kind: 'snake_workflow', title: 'Snake scan', owner: 'app', lock: 'exclusive' },
    state: 'succeeded',
    progress: {
      fraction: 1,
      message: 'Drawing the mosaic: row 1988 of 1988',
      phase: 'drawing',
      items: null,
    },
    result: {
      datasets: [DONE.dataset, DONE.stitched],
      artifacts: [],
      summary: DONE.summary,
      output: {
        dataset: DONE.dataset,
        images: 4,
        sites: 4,
        glass: 0,
        failures: 0,
        seconds: 30.778982,
        ended: 'all_visited',
        stitching: { outcome: 'stitched', dataset: DONE.stitched, summary: DONE.stitchedSummary },
        downloads: [{ label: 'Everything (ZIP)', file: { of: 'archive' }, secondary: false }],
      },
    },
    error: null,
    cancel: null,
    submitted: '2027-01-01T19:02:02.1154713Z',
    started: '2027-01-01T19:02:02.1396793Z',
    ended: '2027-01-01T19:02:38.5964851Z',
  } as unknown as ScanJob
}

/** The Z-stack's job, as `run` ended with it. */
export function zStackJob(): ScanJob {
  return {
    id: Z_STACK.job,
    spec: { kind: 'z_stack', title: 'Z-stack', owner: 'app', lock: 'exclusive' },
    state: 'succeeded',
    progress: { fraction: 1, message: 'Back to the start', phase: null, items: null },
    result: {
      datasets: [Z_STACK.dataset],
      artifacts: [],
      summary: 'Took a z-stack of 9 planes, 2 µm apart, from -8.00 to 8.00 µm',
      output: { dataset: Z_STACK.dataset, start_um: 0, planes: [] },
    },
    submitted: '2027-01-01T19:04:46.949Z',
    started: '2027-01-01T19:04:46.954Z',
    ended: '2027-01-01T19:04:57.714Z',
  } as unknown as ScanJob
}

/** What a scan's dataset is, for `details`. */
export interface DatasetParts {
  readonly id: string
  readonly name: string
  readonly kind?: 'scan' | 'stack' | 'result'
  readonly state: 'writing' | 'complete' | 'incomplete'
  readonly frames: number
  readonly planned?: number | null
}

/** The snake's dataset, as it ended. */
export const DONE_DATASET: DatasetParts = {
  id: DONE.dataset,
  name: 'Snake scan 2027-01-01 19:02:08 UTC',
  state: 'complete',
  frames: 4,
  planned: 4,
}

/** A scan's dataset as the Gallery's details give it (P1.19), as the server gave its own. */
export function detailsOf(parts: DatasetParts): Details {
  const at = `/api/v1/captures/${parts.id}`
  const created = '2027-01-01T19:02:08Z'
  const kind = parts.kind ?? 'scan'
  return {
    entry: {
      card: {
        dataset: parts.id,
        card_type: `tetera.${kind}`,
        name: parts.name,
        kind,
        state: parts.state,
        created,
        fields: [],
        actions: [],
        downloads: [
          { label: 'Everything (ZIP)', file: { of: 'archive' }, secondary: false },
          { label: 'Metadata (JSON)', file: { of: 'metadata' }, secondary: true },
        ],
        viewer: { type: 'frames' },
        messages: [],
      },
      frames: parts.frames,
      planned: parts.planned ?? null,
      links: {
        thumbnail: `${at}/thumbnail`,
        downloads: [`${at}/zip`, `${at}/metadata`],
        viewer: `${at}/frames/{index}/preview`,
        delete: at,
      },
    },
    dataset: {
      id: parts.id,
      project: '01a2d2a1-8195-7e51-a47f-03b32a9bc1e1',
      name: parts.name,
      kind,
      state: parts.state,
      reason: null,
      created,
      finished: parts.state === 'writing' ? null : '2027-01-01T19:02:32.92Z',
      frames: parts.frames,
      planned: parts.planned ?? null,
      artifacts: 0,
      bytes: 0,
      workflow: 'snake_workflow',
    },
    spec: { name: parts.name, kind, planned: parts.planned ?? null, metadata: {} },
    artifacts: [],
  } as unknown as Details
}

/** The first tile of the snake's mosaic, as `/tiles` outlined it once one frame was drawn. */
export const ONE_TILE = {
  dataset: DONE.dataset,
  frames: 1,
  width: 1024,
  height: 768,
  scale: 0.64,
  tiles: [
    {
      frame: 0,
      site: { index: 0, column: 0, row: 0 },
      x: 0,
      y: 0,
      width: 1024,
      height: 768,
      stage: { x: 0, y: 0 },
    },
  ],
  passed: [],
  calibration: null,
  finished: false,
}

/** The snake's mosaic's outline, all four frames drawn, as it finished. */
export const FOUR_TILES = {
  dataset: DONE.dataset,
  frames: 4,
  width: 1023,
  height: 767,
  scale: 0.3878100960793905,
  tiles: [
    [0, 0, 0, 0.005885343224411735, 0, 0],
    [1, 1, 403.49787819322506, 0, 249.6875, 0],
    [2, 2, 403.50384627297535, 302.71324054150466, 249.6875, 189.0625],
    [3, 3, 0.005968079750325496, 302.719125884729, 0, 189.0625],
  ].map(([frame = 0, index = 0, x, y, sx, sy]) => ({
    frame,
    site: { index, column: index === 1 || index === 2 ? 1 : 0, row: index >= 2 ? 1 : 0 },
    x,
    y,
    width: 620,
    height: 465,
    stage: { x: sx, y: sy },
  })),
  passed: [],
  calibration: null,
  finished: true,
}

/** The instrument's status: its jobs, and its lock's holder, if any. */
export function statusWith({
  jobs = [],
  holder,
  moving = false,
}: {
  jobs?: readonly unknown[]
  /** The title of the job that holds the lock. */
  holder?: string
  /** A move holds the lock, as the stage's `move_absolute` claims it, outside any job. */
  moving?: boolean
} = {}): unknown {
  const at = '2027-01-01T19:00:00Z'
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
          kind: 'sequence',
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

/** A scan's job as the status lists it. */
export function scanJob(id: string, kind = 'snake_workflow', title = 'Snake scan'): unknown {
  const started = '2027-01-01T19:02:02.14Z'
  return { id, kind, title, owner: 'app', state: 'running', submitted: started, started }
}

const object = { type: 'object' } as const

/** A workflow's Thing, as the server serves it: its settings, their panel and `run`. */
function workflow(
  title: string,
  values: Readonly<Record<string, unknown>>,
  panel?: unknown,
): ServedThing {
  const typeOf = (value: unknown): 'boolean' | 'number' | 'string' =>
    typeof value === 'boolean' ? 'boolean' : typeof value === 'number' ? 'number' : 'string'
  const properties = Object.fromEntries(
    Object.entries(values).map(([name, value]) => [name, { type: typeOf(value) }]),
  )
  return {
    title,
    properties:
      panel === undefined
        ? properties
        : { ...properties, settings_ui: { ...object, readOnly: true } },
    actions: { run: { input: object, output: object } },
    values: panel === undefined ? values : { ...values, settings_ui: panel },
  }
}

function things(): Record<string, ServedThing> {
  return {
    extensions: {
      title: 'Extensions',
      properties: { workflows: { type: 'array', readOnly: true } },
      values: { workflows: WORKFLOWS },
    },
    snake_workflow: workflow(
      'Snake scan',
      { columns: 3, rows: 2, at_each_site: 'smart_stack', stitch_automatically: true, name: '' },
      SNAKE_PANEL,
    ),
    histo_scan_workflow: workflow(
      'Histo scan',
      { range_um: 5000, stitch_automatically: true },
      HISTO_PANEL,
    ),
    z_stack: workflow('Z-stack', { planes: 9 }, Z_STACK_PANEL),
    spiral_scan: workflow('Spiral scan', {}),
    gallery: {
      title: 'Gallery',
      actions: { details: { input: object, output: object } },
      events: { changed: { data: object } },
    },
    status: {
      title: 'Status',
      properties: { status: { ...object, readOnly: true } },
      values: { status: statusWith() },
    },
  }
}

/** The scans the fake service serves, whose runs a test follows. */
export const SERVED = ['snake_workflow', 'histo_scan_workflow', 'z_stack', 'spiral_scan'] as const

/** A live mosaic as the fake service draws it: its picture's bytes and its outline. */
interface Drawn {
  readonly frames: number
  readonly outline: unknown
}

/** The fake service, as the Slide Scan tab's tests drive it. */
export class ScanService extends Service {
  /** What the Gallery's details say, by dataset. */
  readonly described = new Map<string, Details>()
  /** Each scan's live mosaic, by dataset, once one is drawn. */
  readonly mosaics = new Map<string, Drawn>()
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
    // Each scan's runs going, as teta-wot lists an action's invocations.
    for (const id of SERVED) {
      this.server.routes.set(`GET /api/v1/${id}/run`, () =>
        json(
          this.scans(id)
            .map((run) => run.record)
            .filter((record) => record.status === 'pending' || record.status === 'running'),
        ),
      )
    }
    this.answer('gallery', 'details', () => {
      const asked = this.server.requests('POST /api/v1/gallery/details').at(-1)
      const { dataset } = JSON.parse(asked?.body ?? '{}') as { dataset?: string }
      const found = dataset === undefined ? undefined : this.described.get(dataset)
      if (found === undefined) return json({ detail: `There is no dataset ${dataset}.` }, 404)
      this.#answered += 1
      const id = `details-${this.#answered}`
      return json(
        invocationRecord(id, 'completed', {
          thing: 'gallery',
          actionName: 'details',
          output: found,
        }),
        201,
      )
    })
  }

  /** The mosaic routes for dataset `id`: 404 until one is drawn, as P4.05 answers. */
  #serveMosaic(id: string): void {
    const none = () =>
      json({ detail: `dataset ${id} has no live mosaic yet`, status: 404, title: 'Not found' }, 404)
    this.server.routes.set(`GET /api/v1/mosaics/${id}`, () => {
      const drawn = this.mosaics.get(id)
      if (drawn === undefined) return none()
      return new Response(new Blob([`jpeg of ${drawn.frames}`], { type: 'image/jpeg' }), {
        status: 200,
        headers: {
          'content-type': 'image/jpeg',
          'cache-control': 'no-store',
          'mosaic-frames': String(drawn.frames),
        },
      })
    })
    this.server.routes.set(`GET /api/v1/mosaics/${id}/tiles`, () => {
      const drawn = this.mosaics.get(id)
      if (drawn === undefined) return none()
      return new Response(JSON.stringify(drawn.outline), {
        status: 200,
        headers: { 'content-type': 'application/json', 'mosaic-frames': String(drawn.frames) },
      })
    })
  }

  /** The runs of scan `id`, or of every scan, in order. */
  scans(id?: string): Run[] {
    return this.runs.filter(
      (run) =>
        run.action === 'run' && (id === undefined ? run.thing !== 'gallery' : run.thing === id),
    )
  }

  /** The last run of a scan; throws if none has been asked for. */
  lastRun(): Run {
    const run = this.scans().at(-1)
    if (run === undefined) throw new Error('no scan was run')
    return run
  }

  /** `lines` said in `run`'s log, after those it has. */
  say(run: Run, lines: readonly (readonly [string, string])[]): void {
    run.record = { ...run.record, log: [...run.record.log, ...logOf(lines)] }
  }

  /** A run of scan `id` started as a script would start one, through the API. */
  async startElsewhere(id: (typeof SERVED)[number] = 'snake_workflow'): Promise<Run> {
    const answer = await this.server.fetch(`${ROOT}${id}/run`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ settings: {} }),
    })
    if (answer.status !== 201) throw new Error(`the run wasn't started: ${answer.status}`)
    return this.lastRun()
  }

  /** The dataset `parts` describe, in the Gallery, with its mosaic's routes. */
  holds(parts: DatasetParts): void {
    this.described.set(parts.id, detailsOf(parts))
    this.#serveMosaic(parts.id)
  }

  /** Dataset `id`'s mosaic drawn with `frames` images, as `outline` outlines it. */
  draws(id: string, frames: number, outline: unknown): void {
    this.mosaics.set(id, { frames, outline })
  }

  /** The Gallery tells of a change to dataset `id`, on its streams of events open. */
  changed(id: string, what: 'created' | 'updated' | 'finished' = 'updated'): void {
    const change = {
      what,
      project: '01a2d2a1-8195-7e51-a47f-03b32a9bc1e1',
      dataset: id,
      kind: 'scan',
    }
    for (const stream of this.#events) if (stream.open) stream.send(change, 'changed')
  }

  /** The instrument's status, with `parts`' jobs and holder, as the service says it. */
  status(parts: Parameters<typeof statusWith>[0] = {}): void {
    this.tell('status', 'status', statusWith(parts))
  }
}
