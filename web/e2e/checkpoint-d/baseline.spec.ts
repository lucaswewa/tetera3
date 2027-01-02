// Checkpoint D's baseline (P4.10), on the laptop: each step's time on the simulator, under the
// conditions configs/checkpoint-d/ keeps, and each stitch's, as the service's own record of each
// run says it, from its start to its end; the downloads' as they came. Measured and recorded,
// never asserted: budgets wait for `cargo xtask perf` (plan §2, rule 6). It runs only with
// TETERA_BASELINE=1, never in the gates, and alone. The release build is measured by naming it,
// TETERA_SERVER=target\release\tetera-server.exe, as Checkpoint C's baseline measured it. The
// steps run through the service, as the checkpoint's specs run them through the app: the
// calibration set taken as each run starts; step 1's histo scan, its stitch within it; step 3's
// 4 × 3 snake, run whole rather than cancelled, so that a field's time is its twelfth, then
// stitched from its dataset, as its card's Stitch stitches it; step 4's ZIP and overview; and
// step 5's minute of timelapse, with each point's autofocus. Step 2 is the viewer's, in the page,
// with nothing of the service's to time: its time is its step's in the specs' report. What each
// measured goes to the test's output, and to the folder TETERA_BASELINE_OUT names, if it names
// one, as `checkpoint-d-<profile>.md`. Its server computes on the graphics card where there is
// one, as every baseline's does (`measuring()`), and says which; TETERA_FORCE_CPU=1 measures it
// on the processor, as the end-to-end tests run it.
import { mkdir, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { performance } from 'node:perf_hooks'
import { API_PREFIX, expect, test } from '../api/service.js'
import { serverMeasured } from '../checkpoint-b/measure.js'
import { position, read, type Invocation } from '../checkpoint-c/harness.js'
import { DEVICES, NAMES, RANGE_UM, START, calibrated, outputOf, ran } from './harness.js'

test.use({ serviceDevices: DEVICES })

test.skip(process.env.TETERA_BASELINE !== '1', 'the baseline runs only with TETERA_BASELINE=1')

/** A run's record, with the times the service gives it, local, to the microsecond. */
interface Timed extends Invocation {
  timeStarted?: string | null
  timeCompleted?: string | null
}

/** One measured run: its step, what ran, how long it took, s, and what it said of itself. */
interface Took {
  step: string
  what: string
  seconds: number
  said: string
}

/** How long `record`'s run took, s, as the service's record of it says. */
const secondsOf = (record: Timed) =>
  (Date.parse(record.timeCompleted ?? '') - Date.parse(record.timeStarted ?? '')) / 1_000

/** What a run's job said of itself, in its summary. */
const summaryOf = (record: Invocation) =>
  (record.output as { result?: { summary?: string } } | undefined)?.result?.summary ?? ''

/** A scan's output, as far as the baseline reads it (P4.02). */
interface ScanOutput {
  readonly dataset: string
  readonly images: number
  readonly sites: number
  readonly stitching: { readonly outcome: string; readonly dataset?: string; summary?: string }
}

test('each step’s time on the simulator, and each stitch’s, under Checkpoint D’s conditions', async ({
  service,
}, info) => {
  test.setTimeout(3_600_000)
  const took: Took[] = []
  const timed = async (step: string, thing: string, action: string, input: unknown) => {
    const record = (await ran(service, thing, action, input)) as Timed
    took.push({
      step,
      what: `${thing}/${action}`,
      seconds: secondsOf(record),
      said: summaryOf(record),
    })
    return record
  }
  /** How long `work` took, s, by this process's clock, for what the service doesn't time. */
  const clocked = async (step: string, what: string, work: () => Promise<string>) => {
    const from = performance.now()
    const said = await work()
    took.push({ step, what, seconds: (performance.now() - from) / 1_000, said })
  }
  const focus = (step: string) => timed(step, 'autofocus', 'run', { settings: {} })

  await clocked(
    'Before',
    'the records seeded, and the set: flat, white balance, darks',
    async () => {
      const set = await calibrated(service)
      return `at ${set.exposure} ms, the sensor's offset ${set.black.toFixed(1)}`
    },
  )

  // Step 1: the histo scan from START, stitched within it.
  const { z } = await position(service)
  await timed('1', 'stage', 'move_absolute', { ...START, z })
  await focus('1')
  const histo = await timed('1', 'histo_scan_workflow', 'run', {
    settings: { range_um: RANGE_UM, name: NAMES.histo },
  })
  const scanned = outputOf(histo) as ScanOutput
  expect(scanned.stitching.outcome, JSON.stringify(scanned)).toBe('stitched')
  const stitchSaid = scanned.stitching.summary ?? ''
  const stitchTook = Number(/ in ([0-9.]+) s$/.exec(stitchSaid.replace(/\.$/, ''))?.[1])
  took.push({
    step: '1',
    what: 'its stitch, within the scan',
    seconds: stitchTook,
    said: stitchSaid,
  })

  // Step 3: the 4 × 3 snake, whole, then stitched from its dataset, as its card does.
  await focus('3')
  const snake = await timed('3', 'snake_workflow', 'run', {
    settings: { columns: 4, rows: 3, name: NAMES.snake, stitch_automatically: false },
  })
  const snaked = outputOf(snake) as ScanOutput
  took.push({
    step: '3',
    what: 'a field of the snake, its twelfth',
    seconds: secondsOf(snake) / Math.max(snaked.sites, 1),
    said: `${snaked.images} images from ${snaked.sites} sites`,
  })
  await timed('3', 'stitch', 'run', { settings: { dataset: snaked.dataset } })

  // Step 4: the histo scan's ZIP, and its stitched image's overview.
  const fetched = async (path: string) => {
    const answer = await fetch(`${service.url}${API_PREFIX}/${path}`)
    expect(answer.status, path).toBe(200)
    const bytes = (await answer.arrayBuffer()).byteLength
    return `${(bytes / 1e6).toFixed(1)} MB`
  }
  await clocked('4', 'the scan’s ZIP', () => fetched(`captures/${scanned.dataset}/zip`))
  await clocked('4', 'the overview, a JPEG', () =>
    fetched(`captures/${scanned.stitching.dataset}/artifacts/overview.jpg`),
  )

  // Step 5: a minute's timelapse, a frame every 10 s, autofocus before each.
  await focus('5')
  await timed('5', 'sequence', 'run', {
    settings: { interval_s: 10, duration_s: 60, autofocus: true, name: NAMES.timelapse },
  })

  const server = serverMeasured()
  const { backend } = (await read(service, 'system', 'properties').catch(() => ({
    backend: { name: 'unknown', why: 'the service didn’t say' },
  }))) as { backend: { name: string; why: string } }
  const on = backend.name === 'cuda' ? 'on the graphics card, by CUDA' : 'on the processor'
  const said = [
    `Each step’s time on the simulator under Checkpoint D’s conditions, measured ` +
      `${new Date().toISOString()} with ${server.path}, the ${server.profile} build, ` +
      `computing ${on} (${backend.why}), by e2e/checkpoint-d/baseline.spec.ts, as the ` +
      'service’s record of each run says it, the downloads and the calibration set by the ' +
      'test’s clock:',
    '',
    '| Step | Run | Took, s | What it said |',
    '|---|---|---:|---|',
    ...took.map(
      (one) =>
        `| ${one.step} | ${one.what.includes('/') ? `\`${one.what}\`` : one.what} | ` +
        `${one.seconds.toFixed(1)} | ${one.said.replace(/\|/g, '\\|')} |`,
    ),
    '',
  ].join('\n')
  console.log(said)
  await writeFile(info.outputPath('steps.md'), said)
  const out = process.env.TETERA_BASELINE_OUT
  if (out !== undefined && out !== '') {
    await mkdir(out, { recursive: true })
    await writeFile(join(out, `checkpoint-d-${server.profile}.md`), said)
  }
})
