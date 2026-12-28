// What Checkpoint B's baseline measures on a camera (P2.19), after Checkpoint A's (P1.30's
// e2e/checkpoint-a/baseline.spec.ts): the preview's frame rate and latency, as the page's frames
// arrive, from their headers, and the service's own figures for its stream, read five times on
// the way. Measured and recorded, never asserted: budgets wait for `cargo xtask perf` (plan §2,
// rule 6). Each figure a median, with its 95th percentile beside it.
import { writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import type { Page, TestInfo } from '@playwright/test'
import { expect, read, type Arrival, type Service } from './harness.js'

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
  stats: {
    rate: number
    replaced: number
    on_gpu: boolean
    mean: { convert: number; recipe: number; total: number }
  }
}

async function socketStream(service: Service): Promise<Stream> {
  const streams = (await read(service, 'preview', 'streams')) as Stream[]
  const running = streams.filter((one) => one.name === 'stream' && one.running)
  expect(running, 'one WebSocket stream running, the page’s').toHaveLength(1)
  return running[0] as Stream
}

/** What was measured on one camera, as the notes record it. */
export interface Measured {
  camera: string
  frames: number
  preview: string
  exposure: string
  pageRate: string
  sentRate: number
  latency: string
  exposureToSent: string
  cameraInterval: string
  cameraLost: string
  jpegKiB: number
  service: { rate: string; convert: string; recipe: string; total: string; onGpu: boolean }
  replaced: number
}

/**
 * The preview's frames on `camera`, `count` of them after `warm` more, from `frames`, the page's
 * frames as they arrive; and the service's own figures, read five times on the way.
 */
export async function measure(
  page: Page,
  service: Service,
  frames: readonly Arrival[],
  camera: string,
  { warm, count }: { warm: number; count: number },
): Promise<Measured> {
  const first = frames.length + warm
  // A bound of a second a frame, past the slowest camera's: never a wait.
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
  // The camera's sequence numbers count every frame it made, or would have made and lost: those
  // the page didn't get were lost by the camera, or replaced in the preview's mailbox before it
  // took them, which `preview`'s streams count apart.
  const intervals = sample
    .slice(1)
    .map((frame, index) => (frame.exposureEnd - at(index).exposureEnd) / 1e6)
  const slots = at(sample.length - 1).sequence - at(0).sequence
  const seconds = (at(sample.length - 1).sentUtc - at(0).sentUtc) / 1e6
  const ms = (pick: (one: Stream) => number) => spread(said.map(pick))
  return {
    camera,
    frames: sample.length,
    preview: `${at(0).width} × ${at(0).height}`,
    exposure: spread(sample.map((frame) => (frame.exposureEnd - frame.exposureStart) / 1e6)),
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
  }
}

/** The figures as a Markdown table, as the notes keep them. */
export function table(measured: readonly Measured[]): string {
  const rows = [
    ['Frames measured', (one: Measured) => String(one.frames)],
    ['Preview, pixels', (one: Measured) => one.preview],
    ['The camera’s exposure, ms', (one: Measured) => one.exposure],
    ['Frame rate, the page’s', (one: Measured) => one.pageRate],
    ['Frame rate, as sent', (one: Measured) => `${one.sentRate} fps`],
    ['Latency, exposure’s end to the page’s acknowledgement, ms', (one: Measured) => one.latency],
    ['Exposure’s end to sent, ms', (one: Measured) => one.exposureToSent],
    [
      'The frames sent, one to the next, by their exposures’ ends, ms',
      (one: Measured) => one.cameraInterval,
    ],
    ['The camera’s frames the page didn’t get', (one: Measured) => one.cameraLost],
    ['The service’s preview rate, previews a second', (one: Measured) => one.service.rate],
    ['The service’s preview, all of it, ms', (one: Measured) => one.service.total],
    ['Its region copied out, ms', (one: Measured) => one.service.convert],
    ['Its recipe and JPEG, ms', (one: Measured) => one.service.recipe],
    ['On the GPU', (one: Measured) => (one.service.onGpu ? 'yes' : 'no')],
    ['Frames replaced before the preview took them', (one: Measured) => String(one.replaced)],
    ['JPEG, KiB', (one: Measured) => String(one.jpegKiB)],
  ] as const
  return [
    `| | ${measured.map((one) => one.camera).join(' | ')} |`,
    `|---|${measured.map(() => '---:').join('|')}|`,
    ...rows.map(([label, cell]) => `| ${label} | ${measured.map(cell).join(' | ')} |`),
  ].join('\n')
}

/** The server measured: TETERA_SERVER's build, or the workspace's debug build. */
export function serverMeasured(): { path: string; profile: 'release' | 'debug' } {
  const path = process.env.TETERA_SERVER ?? 'target\\debug\\tetera-server.exe'
  return { path, profile: /[\\/]release[\\/]/i.test(path) ? 'release' : 'debug' }
}

/**
 * `measured` recorded: in the test's output, in its folder as `<slug>.md`, and in the folder
 * TETERA_BASELINE_OUT names, if it names one, as `<slug>-<profile>.md`.
 */
export async function recorded(
  info: TestInfo,
  slug: string,
  measured: readonly Measured[],
): Promise<void> {
  const server = serverMeasured()
  const said = [
    `The baseline on ${measured.map((one) => one.camera).join(', ')}, measured ` +
      `${new Date().toISOString()} with ${server.path}, the ${server.profile} build, by ` +
      'e2e/checkpoint-b/baseline.spec.ts:',
    '',
    table(measured),
    '',
  ].join('\n')
  console.log(said)
  await writeFile(info.outputPath(`${slug}.md`), said)
  const out = process.env.TETERA_BASELINE_OUT
  if (out !== undefined && out !== '') {
    await writeFile(join(out, `${slug}-${server.profile}.md`), said)
  }
}
