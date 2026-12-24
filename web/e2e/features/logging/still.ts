// A log held still, for the Logging tab's baselines (P1.21): the records a run might keep, of every
// level, at fixed times, which the page reads in place of the service's own. The service under it
// is real, and its own records come and go with what other phases log as they start; these don't,
// so that the baselines change only with the tab's look. The routes answer the page's searches
// over these records, as P1.18's `logs/search` pages them, and its ring and files to match.
import type { Page, Route } from '@playwright/test'
import { API_PREFIX } from '../../api/service.js'

/** A record, as `logs/search` and `record` give it. */
export interface Entry {
  seq: number
  time: string
  level: 'trace' | 'debug' | 'info' | 'warn' | 'error'
  target: string
  message: string
  fields?: Record<string, string>
  invocation?: string
  thing?: string
  action?: string
}

const ORDER = ['trace', 'debug', 'info', 'warn', 'error'] as const

/** A search's input, as far as these routes read it. */
interface Query {
  level?: Entry['level'] | null
  before?: number | null
  after?: number | null
  limit?: number | null
}

const at = (second: number) => new Date(Date.UTC(2026, 11, 23, 9, 0, second)).toISOString()

/** An invocation's records, each naming it. */
function invoked(id: string, thing: string, action: string, records: Omit<Entry, 'seq'>[]) {
  return records.map((record) => ({ ...record, invocation: id, thing, action }))
}

const ZERO = 'the stage’s origin is now its (0, 0, 0) µm'

/** The records, oldest first. */
const RECORDS: Omit<Entry, 'seq'>[] = [
  {
    time: at(0),
    level: 'info',
    target: 'tetera_server::assembly',
    message: 'the compute backend',
    fields: { backend: 'cuda', why: 'CUDA on the NVIDIA GeForce RTX 3070 Ti Laptop GPU, device 0' },
  },
  {
    time: at(1),
    level: 'info',
    target: 'tetera_server::assembly',
    message: 'the device was made',
    fields: { kind: 'sim-stage', role: 'stage' },
  },
  {
    time: at(1),
    level: 'info',
    target: 'tetera_server::assembly',
    message: 'the device was made',
    fields: { kind: 'sim-camera', role: 'camera' },
  },
  {
    time: at(2),
    level: 'debug',
    target: 'tetera_server::assembly',
    message: 'the nodes were registered',
    fields: { nodes: '10' },
  },
  {
    time: at(2),
    level: 'info',
    target: 'tetera_jobs::service',
    message: 'the jobs’ history is open',
    fields: { folder: 'C:\\ProgramData\\Tetera\\jobs', interrupted: '0' },
  },
  {
    time: at(3),
    level: 'info',
    target: 'tetera_server',
    message: 'serving',
    fields: { backend: 'cuda', things: '11', url: 'http://127.0.0.1:5000' },
  },
  ...invoked('0193f3a2-0002-7000-8000-000000000001', 'stage', 'set_zero_position', [
    { time: at(30), level: 'info', target: 'tetera_api_devices::stage', message: ZERO },
  ]),
  ...invoked('0193f3a2-0002-7000-8000-000000000002', 'stage', 'move_relative', [
    { time: at(41), level: 'trace', target: 'tetera_sim_stage', message: 'a step', fields: {} },
    {
      time: at(42),
      level: 'info',
      target: 'tetera_api_devices::stage',
      message: 'the stage arrived',
      fields: { x: '1200', y: '-350', z: '40' },
    },
  ]),
  {
    time: at(60),
    level: 'warn',
    target: 'tetera_api_system::status',
    message: 'the instrument is degraded: camera: disconnected: the cable came out',
  },
  {
    time: at(61),
    level: 'error',
    target: 'tetera_sim_camera',
    message: 'the camera’s stream failed',
    fields: { error: 'the cable came out', frames: '1204' },
  },
  {
    time: at(75),
    level: 'info',
    target: 'tetera_api_system::status',
    message: 'the instrument is healthy again',
  },
  ...[0, 1, 2, 3, 4, 5].flatMap((i) =>
    invoked(`0193f3a2-0002-7000-8000-00000000001${i}`, 'stage', 'set_zero_position', [
      { time: at(120 + 10 * i), level: 'info', target: 'tetera_api_devices::stage', message: ZERO },
    ]),
  ),
  ...invoked('0193f3a2-0002-7000-8000-000000000003', 'capture', 'capture', [
    {
      time: at(180),
      level: 'info',
      target: 'tetera_wf_capture',
      message: 'capturing',
      fields: { exposure_us: '12000', format: 'rgb8' },
    },
    {
      time: at(180),
      level: 'debug',
      target: 'tetera_pipeline',
      message: 'the frame was debayered',
    },
    {
      time: at(181),
      level: 'warn',
      target: 'tetera_wf_capture',
      message: 'the frame came late',
      fields: { late_ms: '35' },
    },
    {
      time: at(182),
      level: 'info',
      target: 'tetera_wf_capture',
      message: 'the capture was saved',
      fields: { dataset: 'Capture 2026-12-23 09:03:02', bytes: '3145728' },
    },
  ]),
  {
    time: at(200),
    level: 'info',
    target: 'teta_wot_server',
    message: 'a client follows the log',
    fields: { from: '127.0.0.1' },
  },
]

/** The records, oldest first, numbered from 1. */
export const STILL: readonly Entry[] = RECORDS.map((entry, i) => ({ ...entry, seq: i + 1 }))

/** The last record's number. */
export const LAST = STILL.length

/** A page of `STILL`, as `logs/search` gives it for `query`. */
export function search(query: Query) {
  const least = ORDER.indexOf(query.level ?? 'trace')
  const limit = Math.min(query.limit ?? 200, 1000)
  const { after, before } = query
  const matching = STILL.filter(
    (entry) =>
      ORDER.indexOf(entry.level) >= least &&
      (after == null || entry.seq > after) &&
      (before == null || entry.seq < before),
  )
  const entries = after == null ? matching.slice(-limit) : matching.slice(0, limit)
  return { entries, more: matching.length > limit, last_seq: LAST }
}

/** The log's files, as `logs/files` gives them. */
export const FILES = [
  {
    name: 'tetera-server.log',
    run: 'this',
    bytes: 24_576,
    modified: at(200),
    href: `${API_PREFIX}/logs/files/tetera-server.log`,
  },
  {
    name: 'tetera-server.previous.log',
    run: 'previous',
    bytes: 1_572_864,
    modified: '2026-12-22T17:30:00.000Z',
    href: `${API_PREFIX}/logs/files/tetera-server.previous.log`,
  },
]

/** An invocation's record as the service gives it, its output that of a search over `STILL`. */
async function answered(route: Route) {
  const response = await route.fetch()
  const record = (await response.json()) as {
    action?: string
    status?: string
    input?: Query
    output?: unknown
  }
  if (record.action?.endsWith('/logs/search') === true && record.status === 'completed') {
    record.output = search(record.input ?? {})
  }
  await route.fulfill({ response, json: record })
}

/** Has the page read `STILL` in place of the service's log, with its ring and its files. */
export async function holdStill(page: Page): Promise<void> {
  await page.route(`**${API_PREFIX}/logs/search`, answered)
  await page.route(`**${API_PREFIX}/action_invocations/*`, answered)
  await page.route(`**${API_PREFIX}/logs/ring`, (route) =>
    route.fulfill({ json: { capacity: 10_000, held: LAST, dropped: 0, last_seq: LAST } }),
  )
  await page.route(`**${API_PREFIX}/logs/files`, (route) => route.fulfill({ json: FILES }))
}
