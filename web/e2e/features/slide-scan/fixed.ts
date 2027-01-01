// The service's answers fixed for the Slide Scan tab's looks (P4.07): a 2 × 2 snake on the
// simulators, as the server said it (docs/notes/P4.07.md, "Hand checks"), going at its third site
// with two of its images drawn, and ended, stitched; its dataset as the Gallery says it, and its
// live mosaic's outline as the server drew it, with a picture drawn where the outline puts each
// tile. A look is taken of what holds still: a scan's lines, times and mosaic change from one run
// to the next, so the page is given these in place of a run's own (page.route), as the Sequence
// tab's looks are.
import type { Page, Route } from '@playwright/test'
import { API_PREFIX } from '../../api/service.js'

/** A line of an invocation's log: its message, at its time on 1 January 2027, in UTC. */
type Line = readonly [string, string]

const JOB = '01a2d2a1-6483-7296-9828-f85ba0ba3f65'
const DATASET = '01a2d2a1-8199-7181-a3a0-f2ed0d69d45c'
const STITCHED = '01a2d2a1-e73b-7516-b870-7292478cc1a7'
const NAME = 'Snake scan 2027-01-01 19:02:08 UTC'
const NAMED = ` job=${JOB} workflow=snake_workflow`

/** The snake's lines as far as its third site's smart stack. */
const TO_SITE_3: readonly Line[] = [
  [`\`snake_workflow\` is queued as job ${JOB}: Snake scan`, '19:02:02.116680'],
  [`job ${JOB} started`, '19:02:02.140191'],
  [
    `Began snake scan: a 2 × 2 snake, a smart stack at each site, from (0, 0, 0) µm, 4 sites planned${NAMED}`,
    '19:02:02.146006',
  ],
  ['0%, moving, 0 of 4: Site 1 of 4, at (0, 0) µm: 0 images taken', '19:02:02.146240'],
  ['0%, imaging, 0 of 4: Site 1 of 4, at (0, 0) µm: 0 images taken', '19:02:02.276054'],
  [`it made dataset ${DATASET}`, '19:02:09.575840'],
  [
    `Site 1 (column 1, row 1) at (0, 0) µm: in focus at 0.354 µm, 1 image${NAMED}`,
    '19:02:10.009871',
  ],
  ['25%, moving, 1 of 4: Site 2 of 4, at (249.579, 0.004) µm: 1 image taken', '19:02:10.010128'],
  ['25%, imaging, 1 of 4: Site 2 of 4, at (249.579, 0.004) µm: 1 image taken', '19:02:10.131452'],
  [
    `Site 2 (column 2, row 1) at (249.579, 0.004) µm: in focus at 0.021 µm, 1 image${NAMED}`,
    '19:02:16.453924',
  ],
  ['50%, moving, 2 of 4: Site 3 of 4, at (249.575, 188.928) µm: 2 images taken', '19:02:16.454086'],
  [
    '50%, imaging, 2 of 4: Site 3 of 4, at (249.575, 188.928) µm: 2 images taken',
    '19:02:16.562633',
  ],
  ['0%: Attempt 1: plane 1 at -18.0 µm', '19:02:16.562925'],
  ['1%: Attempt 1: plane 2 at -16.0 µm', '19:02:17.226080'],
  ['3%: Attempt 1: plane 3 at -14.0 µm', '19:02:17.940167'],
]

/** The rest of its lines: its last sites, its way back, and its stitching. */
const TO_THE_END: readonly Line[] = [
  [
    `Site 3 (column 2, row 2) at (249.575, 188.928) µm: in focus at 0.354 µm, 1 image${NAMED}`,
    '19:02:24.653501',
  ],
  ['75%, moving, 3 of 4: Site 4 of 4, at (-0.004, 188.924) µm: 3 images taken', '19:02:24.653656'],
  ['75%, imaging, 3 of 4: Site 4 of 4, at (-0.004, 188.924) µm: 3 images taken', '19:02:24.797145'],
  [
    `Site 4 (column 1, row 2) at (-0.004, 188.924) µm: in focus at 0.018 µm, 1 image${NAMED}`,
    '19:02:32.773527',
  ],
  ['returning: Taking the stage back', '19:02:32.773625'],
  [`The stage is back where the scan began, (0, 0, 0) µm${NAMED}`, '19:02:32.919205'],
  [`The plan ended: every site was visited${NAMED}`, '19:02:32.919253'],
  [`The scan finished, taking 4 images at 4 sites in 30.8 s${NAMED}`, '19:02:32.919288'],
  ['stitching: Stitching the scan', '19:02:32.958509'],
  [`Stitching 4 tiles of ${NAME} (${DATASET}) job=${JOB} workflow=stitch`, '19:02:32.959838'],
  ['0%, placing, 0 of 4: Placing 4 tiles', '19:02:32.961976'],
  ['40%, placing, 4 of 4: Placing 4 tiles', '19:02:34.990328'],
  [`it made dataset ${STITCHED}`, '19:02:35.583116'],
  [
    `Stitched 4 tiles into 2640 × 1988 pixels, 129 pyramid tiles: 4 pairs used, 0 unsure, 0 missed, in 5.6 s job=${JOB} workflow=stitch`,
    '19:02:38.594798',
  ],
  [
    `The scan was stitched: Stitched 4 tiles into 2640 × 1988 pixels, 129 pyramid tiles: 4 pairs used, 0 unsure, 0 missed, in 5.6 s${NAMED}`,
    '19:02:38.595137',
  ],
]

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
    timeStarted: '2027-01-01T11:02:02.116000',
    timeRequested: '2027-01-01T11:02:02.089677',
    timeCompleted: status === 'completed' ? '2027-01-01T11:02:38.596000' : null,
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

/** The snake's dataset as the Gallery's `details` give it (P1.19), with `frames` taken. */
function detailsOf(state: 'writing' | 'complete', frames: number) {
  const at = `${API_PREFIX}/captures/${DATASET}`
  const created = '2027-01-01T19:02:08Z'
  return {
    entry: {
      card: {
        dataset: DATASET,
        card_type: 'tetera.scan',
        name: NAME,
        kind: 'scan',
        state,
        created,
        thumbnail: null,
        fields: [],
        actions: [],
        downloads: [
          { label: 'Everything (ZIP)', file: { of: 'archive' }, secondary: false },
          { label: 'Metadata (JSON)', file: { of: 'metadata' }, secondary: true },
        ],
        viewer: { type: 'frames' },
        messages: [],
      },
      frames,
      planned: 4,
      links: {
        thumbnail: null,
        downloads: [`${at}/zip`, `${at}/metadata`],
        viewer: `${at}/frames/{index}/preview`,
        delete: at,
      },
    },
    dataset: {
      id: DATASET,
      project: '01a2d2a1-8195-7e51-a47f-03b32a9bc1e1',
      name: NAME,
      kind: 'scan',
      state,
      reason: null,
      created,
      finished: state === 'complete' ? '2027-01-01T19:02:32.92Z' : null,
      frames,
      planned: 4,
      artifacts: 0,
      bytes: 0,
      workflow: 'snake_workflow',
    },
    spec: { name: NAME, kind: 'scan', planned: 4, workflow: 'snake_workflow', metadata: {} },
    artifacts: [],
  }
}

/** A tile of the mosaic's outline, as `/tiles` gives it: its frame, its site, where it lies. */
type Tile = readonly [frame: number, column: number, row: number, x: number, y: number]

/** The mosaic's outline, as the server drew it with `tiles`, `width` by `height` pixels. */
function outlineOf(width: number, height: number, tiles: readonly Tile[], finished: boolean) {
  return {
    dataset: DATASET,
    frames: tiles.length,
    width,
    height,
    scale: 0.3878100960793905,
    tiles: tiles.map(([frame, column, row, x, y]) => ({
      frame,
      site: { index: frame, column, row },
      x,
      y,
      width: 620,
      height: 465,
      stage: { x: column * 249.6875, y: row * 189.0625 },
    })),
    passed: [],
    calibration: null,
    finished,
  }
}

/** The mosaic's picture: a slide's grey field in each tile, with cells, where its outline says. */
function pictureOf(outline: ReturnType<typeof outlineOf>): string {
  const tiles = outline.tiles.map(
    ({ x, y, width, height }, index) => `<g transform="translate(${x} ${y})">
<rect width="${width}" height="${height}" fill="#8a8f96"/>
<circle cx="${200 + index * 40}" cy="${180 + index * 20}" r="70" fill="#6b7078" stroke="#4d5158" stroke-width="5"/>
<circle cx="${420 - index * 30}" cy="${300 - index * 25}" r="48" fill="#757a82" stroke="#4d5158" stroke-width="5"/>
</g>`,
  )
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${outline.width}" height="${outline.height}" viewBox="0 0 ${outline.width} ${outline.height}">
${tiles.join('\n')}
</svg>`
}

/** A scan as the page is given it: its record, its dataset's details, and its mosaic. */
export interface Fixed {
  readonly record: ReturnType<typeof recordOf>
  readonly details: ReturnType<typeof detailsOf>
  readonly outline: ReturnType<typeof outlineOf>
  /** The time the page's clock is held at, for the times it says. */
  readonly now: Date
}

/** The snake going, at its third site, two of its images drawn. */
export const GOING: Fixed = {
  record: recordOf(
    '2629728d-3a23-4c81-834c-ebe37cb17b98',
    'snake_workflow/run',
    'running',
    TO_SITE_3,
  ),
  details: detailsOf('writing', 2),
  outline: outlineOf(
    1023,
    465,
    [
      [0, 0, 0, 0, 0.005885377525585986],
      [1, 1, 0, 403.5002298744273, 0],
    ],
    false,
  ),
  now: new Date('2027-01-01T19:02:18Z'),
}

/** The snake ended: its four sites taken, stitched. */
export const DONE: Fixed = {
  record: recordOf(
    '2629728d-3a23-4c81-834c-ebe37cb17b98',
    'snake_workflow/run',
    'completed',
    [...TO_SITE_3.slice(0, 12), ...TO_THE_END],
    {
      id: JOB,
      spec: { kind: 'snake_workflow', title: 'Snake scan', owner: 'app', lock: 'exclusive' },
      state: 'succeeded',
      progress: {
        fraction: 1,
        message: 'Drawing the mosaic: row 1988 of 1988',
        phase: 'drawing',
        items: null,
      },
      result: {
        datasets: [DATASET, STITCHED],
        artifacts: [],
        summary: 'Scanned 4 sites, taking 4 images in 30.8 s: every site was visited; stitched',
        output: {
          dataset: DATASET,
          images: 4,
          sites: 4,
          glass: 0,
          failures: 0,
          seconds: 30.778982,
          ended: 'all_visited',
          stitching: {
            outcome: 'stitched',
            dataset: STITCHED,
            summary:
              'Stitched 4 tiles into 2640 × 1988 pixels, 129 pyramid tiles: 4 pairs used, 0 unsure, 0 missed, in 5.6 s',
          },
          downloads: [{ label: 'Everything (ZIP)', file: { of: 'archive' }, secondary: false }],
        },
      },
      error: null,
      cancel: null,
      submitted: '2027-01-01T19:02:02.1154713Z',
      started: '2027-01-01T19:02:02.1396793Z',
      ended: '2027-01-01T19:02:38.5964851Z',
    },
  ),
  details: detailsOf('complete', 4),
  outline: outlineOf(
    1023,
    767,
    [
      [0, 0, 0, 0, 0.005885343224411735],
      [1, 1, 0, 403.49787819322506, 0],
      [2, 1, 1, 403.50384627297535, 302.71324054150466],
      [3, 0, 1, 0.005968079750325496, 302.719125884729],
    ],
    true,
  ),
  now: new Date('2027-01-01T19:02:40Z'),
}

/** An invocation of the Gallery's `details`, ended at once with `output`. */
const answered = (n: number, output: unknown) =>
  recordOf(
    `01a2d2a1-0000-7000-8000-${String(n).padStart(12, '0')}`,
    'gallery/details',
    'completed',
    [],
    output,
  )

/**
 * The page given `scan` in place of the service's: the run Start begins, its invocation as it is
 * read, the Gallery's details of its dataset, and its live mosaic's picture and outline; and its
 * clock held at the scan's `now`. Everything else is the service's own.
 */
export async function given(page: Page, scan: Fixed): Promise<void> {
  await page.clock.setFixedTime(scan.now)
  let asked = 0
  const fulfil = (route: Route, record: unknown) => route.fulfill({ status: 201, json: record })
  const frames = { 'mosaic-frames': String(scan.outline.frames), 'cache-control': 'no-store' }
  await page.route(`**${API_PREFIX}/snake_workflow/run`, (route) =>
    route.request().method() === 'POST' ? fulfil(route, scan.record) : route.continue(),
  )
  await page.route(`**${API_PREFIX}/action_invocations/${scan.record.id}`, (route) =>
    route.request().method() === 'GET' ? route.fulfill({ json: scan.record }) : route.continue(),
  )
  await page.route(`**${API_PREFIX}/gallery/details`, (route) =>
    fulfil(route, answered((asked += 1), scan.details)),
  )
  await page.route(`**${API_PREFIX}/mosaics/${DATASET}`, (route) =>
    route.fulfill({ contentType: 'image/svg+xml', headers: frames, body: pictureOf(scan.outline) }),
  )
  await page.route(`**${API_PREFIX}/mosaics/${DATASET}/tiles`, (route) =>
    route.fulfill({ headers: frames, json: scan.outline }),
  )
}
