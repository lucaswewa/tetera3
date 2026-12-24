// The checkpoint's baseline (P1.30), on the laptop: the preview's frame rate and latency, the
// simulated camera's frame time, and a capture's time, measured and recorded, never asserted.
// Budgets wait for the performance suite, `cargo xtask perf` (plan §2, rule 6). It runs only with
// TETERA_BASELINE=1, never in the gates, against the server on the simulated devices serving the
// built app itself, as the checkpoint's script runs it: `npm run build` first. Three scenes, each
// on View: the checkpoint's own, blobs at 10×; tissue at 10×; and tissue at 40×, where P1.22
// found that the specimen's 128 MiB cache can't hold a frame's tiles. What it measured goes to
// the test's output, and to the file TETERA_BASELINE_OUT names, if it names one.
import { writeFile } from 'node:fs/promises'
import type { Page } from '@playwright/test'
import {
  FIRST_LOAD,
  SIMULATED,
  expect,
  invoke,
  live,
  read,
  servingTheApp,
  test,
  write,
  type Service,
} from './checkpoint.js'
import { USE } from './steps.js'

test.use({ ...USE, serviceDevices: SIMULATED })

/** A preview frame as it arrived, from its header (web/src/features/live-image/header.ts). */
interface Arrival {
  /** The camera's sequence number. */
  sequence: number
  /** Its exposure's end, ns on the instrument's monotonic clock. */
  exposureEnd: number
  /** Its exposure's end, and when the service sent it, µs since the epoch. */
  exposureEndUtc: number
  sentUtc: number
  /** The preview's size, pixels, and its JPEG's, bytes. */
  width: number
  height: number
  bytes: number
  /** From the last acknowledged frame's exposure's end to its acknowledgement, ms. */
  latency: number | undefined
}

/** `payload` read as a preview frame, if it is one. */
function arrival(payload: Buffer): Arrival | undefined {
  if (payload.length < 72 || payload.toString('latin1', 0, 4) !== 'TPV1') return undefined
  const length = payload.readUInt16LE(4)
  const u64 = (at: number) => Number(payload.readBigUInt64LE(at))
  const latency = payload.readUInt32LE(64)
  return {
    sequence: u64(8),
    exposureEnd: u64(24),
    exposureEndUtc: u64(32),
    sentUtc: u64(40),
    width: payload.readUInt32LE(48),
    height: payload.readUInt32LE(52),
    bytes: payload.length - length,
    latency: latency === 0xffff_ffff ? undefined : latency / 1000,
  }
}

/** The page's preview frames, as they arrive over its sockets. */
function heard(page: Page): Arrival[] {
  const frames: Arrival[] = []
  page.on('websocket', (socket) =>
    socket.on('framereceived', ({ payload }) => {
      const frame = typeof payload === 'string' ? undefined : arrival(payload)
      if (frame !== undefined) frames.push(frame)
    }),
  )
  return frames
}

/** `values` at the fraction `at` of the way through, sorted: the median at 0.5. */
function quantile(values: readonly number[], at: number): number {
  const sorted = [...values].sort((a, b) => a - b)
  return sorted[Math.round(at * (sorted.length - 1))] ?? Number.NaN
}

/** A median and 95th percentile, to a tenth. */
const spread = (values: readonly number[]) =>
  `${quantile(values, 0.5).toFixed(1)} (p95 ${quantile(values, 0.95).toFixed(1)})`

/** The WebSocket's stream, as `preview`'s `streams` says it. */
interface Stream {
  name: string
  running: boolean
  params: { width: number; height: number; quality: number; max_rate: number }
  stats: {
    previews: number
    replaced: number
    rate: number
    on_gpu: boolean
    mean: { convert: number; plan: number; recipe: number; total: number }
  }
  latency?: number | null
}

async function socketStream(service: Service): Promise<Stream> {
  const streams = (await read(service, 'preview', 'streams')) as Stream[]
  const running = streams.filter((one) => one.name === 'stream' && one.running)
  expect(running, 'one WebSocket stream running, the page’s').toHaveLength(1)
  return running[0] as Stream
}

/** What one scene measured, as the notes record it. */
interface Scene {
  scene: string
  frames: number
  preview: string
  pageRate: string
  sentRate: number
  latency: string
  exposureToSent: string
  cameraInterval: string
  cameraLost: string
  jpegKiB: number
  service: { rate: string; convert: string; recipe: string; total: string; onGpu: boolean }
  replaced: number
  captures: { count: number; total: string; running: string }
}

/**
 * The preview's frames over `count` frames after `warm` more, and the service's own figures read
 * five times on the way; then `captures` captures, one after another.
 */
async function measure(
  page: Page,
  service: Service,
  frames: readonly Arrival[],
  scene: string,
  { warm, count, captures }: { warm: number; count: number; captures: number },
): Promise<Scene> {
  const first = frames.length + warm
  // A bound of a second a frame, past the slowest seen: never a wait.
  const bound = { timeout: (warm + count) * 1_000 + 30_000 }
  await expect.poll(() => frames.length, bound).toBeGreaterThanOrEqual(first)
  const said: Stream[] = []
  for (let fifth = 1; fifth <= 5; fifth += 1) {
    await expect
      .poll(() => frames.length, bound)
      .toBeGreaterThanOrEqual(first + Math.ceil((count * fifth) / 5))
    said.push(await socketStream(service))
  }
  const pageRate = (await page.locator('main .live-image .rate').first().textContent()) ?? ''
  const sample = frames.slice(first, first + count)
  const at = (index: number) => sample[index] as Arrival
  // Every frame the camera made reached the page, as none was replaced: its sequence numbers
  // count the frames it would have taken, and those it lost falling behind.
  const intervals = sample
    .slice(1)
    .map((frame, index) => (frame.exposureEnd - at(index).exposureEnd) / 1e6)
  const slots = at(sample.length - 1).sequence - at(0).sequence
  const seconds = (at(sample.length - 1).sentUtc - at(0).sentUtc) / 1e6
  const ms = (pick: (one: Stream) => number) => spread(said.map(pick))

  const jobs: { total: number; running: number }[] = []
  for (let made = 0; made < captures; made += 1) {
    const record = await invoke(service, 'capture', 'run', { title: `Baseline, ${scene}` })
    const job = record.output as {
      state: string
      submitted: string
      started: string
      ended: string
    }
    expect(job.state, 'the capture’s job').toBe('succeeded')
    jobs.push({
      total: Date.parse(job.ended) - Date.parse(job.submitted),
      running: Date.parse(job.ended) - Date.parse(job.started),
    })
  }

  return {
    scene,
    frames: sample.length,
    preview: `${at(0).width} × ${at(0).height}`,
    pageRate: pageRate.replace(/^Frame rate: /, ''),
    sentRate: Number(((sample.length - 1) / seconds).toFixed(1)),
    latency: spread(
      sample.flatMap((frame) => (frame.latency === undefined ? [] : [frame.latency])),
    ),
    exposureToSent: spread(sample.map((frame) => (frame.sentUtc - frame.exposureEndUtc) / 1000)),
    cameraInterval: spread(intervals),
    cameraLost: `${slots - (sample.length - 1)} of ${slots}`,
    jpegKiB: Math.round(sample.reduce((sum, frame) => sum + frame.bytes, 0) / sample.length / 1024),
    service: {
      rate: spread(said.map((one) => one.stats.rate)),
      convert: ms((one) => one.stats.mean.convert),
      recipe: ms((one) => one.stats.mean.recipe),
      total: ms((one) => one.stats.mean.total),
      onGpu: said.every((one) => one.stats.on_gpu),
    },
    replaced: (said.at(-1)?.stats.replaced ?? 0) - (said[0]?.stats.replaced ?? 0),
    captures: {
      count: jobs.length,
      total: spread(jobs.map((job) => job.total)),
      running: spread(jobs.map((job) => job.running)),
    },
  }
}

/** The scenes' figures as a Markdown table, as the notes keep them. */
function table(scenes: readonly Scene[]): string {
  const rows = [
    ['Frames measured', (one: Scene) => String(one.frames)],
    ['Preview, pixels', (one: Scene) => one.preview],
    ['Frame rate, the page’s', (one: Scene) => one.pageRate],
    ['Frame rate, as sent', (one: Scene) => `${one.sentRate} fps`],
    ['Latency, exposure’s end to the page’s acknowledgement, ms', (one: Scene) => one.latency],
    ['Exposure’s end to sent, ms', (one: Scene) => one.exposureToSent],
    ['The camera’s frames, one to the next, ms', (one: Scene) => one.cameraInterval],
    ['The camera’s frames lost, falling behind', (one: Scene) => one.cameraLost],
    ['The service’s preview rate, previews a second', (one: Scene) => one.service.rate],
    ['The service’s preview, all of it, ms', (one: Scene) => one.service.total],
    ['Its region copied out, ms', (one: Scene) => one.service.convert],
    ['Its recipe and JPEG, ms', (one: Scene) => one.service.recipe],
    ['On the GPU', (one: Scene) => (one.service.onGpu ? 'yes' : 'no')],
    ['Frames replaced before the preview took them', (one: Scene) => String(one.replaced)],
    ['JPEG, KiB', (one: Scene) => String(one.jpegKiB)],
    ['A capture, submitted to ended, ms', (one: Scene) => one.captures.total],
    ['A capture, running, ms', (one: Scene) => one.captures.running],
  ] as const
  return [
    `| | ${scenes.map((one) => one.scene).join(' | ')} |`,
    `|---|${scenes.map(() => '---:').join('|')}|`,
    ...rows.map(([label, cell]) => `| ${label} | ${scenes.map(cell).join(' | ')} |`),
  ].join('\n')
}

test('the baseline: the preview, the camera and a capture, at 10× and at 40×', async ({
  page,
  service,
}, info) => {
  test.skip(process.env.TETERA_BASELINE !== '1', 'the baseline runs only with TETERA_BASELINE=1')
  test.setTimeout(900_000)
  await servingTheApp(service)
  const frames = heard(page)
  await page.goto(`${service.url}/#/view`)
  await live(page, 5, FIRST_LOAD)

  const scenes = [
    await measure(page, service, frames, 'Blobs, 10×', { warm: 15, count: 300, captures: 10 }),
  ]
  await write(service, 'simulation', 'sample_type', 'tissue')
  scenes.push(
    await measure(page, service, frames, 'Tissue, 10×', { warm: 15, count: 300, captures: 10 }),
  )
  // 40×, as P1.22's frame times have it: the camera's own settings, taken as the server starts,
  // and the page opened again at its new port.
  await write(service, 'camera', 'magnification', 40)
  await write(service, 'camera', 'numerical_aperture', 0.65)
  await service.stop()
  await service.restart()
  const truth = (await read(service, 'simulation', 'camera_truth')) as {
    objective: { magnification: number; numerical_aperture: number }
  }
  expect(truth.objective).toMatchObject({ magnification: 40, numerical_aperture: 0.65 })
  await write(service, 'simulation', 'sample_type', 'tissue')
  await page.goto(`${service.url}/#/view`)
  await live(page, 3, FIRST_LOAD)
  scenes.push(
    await measure(page, service, frames, 'Tissue, 40×', { warm: 5, count: 60, captures: 5 }),
  )

  const said = [
    `The baseline, measured ${new Date().toISOString()}, by e2e/checkpoint-a/baseline.spec.ts:`,
    '',
    table(scenes),
    '',
  ].join('\n')
  console.log(said)
  await writeFile(info.outputPath('baseline.md'), said)
  const out = process.env.TETERA_BASELINE_OUT
  if (out !== undefined && out !== '') await writeFile(out, said)
})
