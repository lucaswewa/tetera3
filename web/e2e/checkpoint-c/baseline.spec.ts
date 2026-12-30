// Checkpoint C's baseline (P3.11), on the laptop: each calibration's time on the simulator, under
// the conditions configs/checkpoint-c/ keeps, as the service's own record of each run says it,
// from its start to its end. Measured and recorded, never asserted: budgets wait for
// `cargo xtask perf` (plan §2, rule 6). It runs only with TETERA_BASELINE=1, never in the gates,
// and alone. The release build is measured by naming it, TETERA_SERVER=target\release\
// tetera-server.exe, as P1.30's notes measured it. Each runs as the wizard runs it, in its order,
// then those it runs within the camera's calibration, each on its own, as Settings runs them, and
// the colour matrix on the colour chart, the backlash, and the stacks. What each measured goes to
// the test's output, and to the folder TETERA_BASELINE_OUT names, if it names one, as
// `calibrations-<profile>.md`. Its server computes on the graphics card where there is one, as
// every baseline's does (`measuring()`), and says which; TETERA_FORCE_CPU=1 measures it on the
// processor, as the end-to-end tests run it.
import { mkdir, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { API_PREFIX, expect, test, type Service } from '../api/service.js'
import { serverMeasured } from '../checkpoint-b/measure.js'
import {
  A_RUN,
  DEVICES,
  STACKS,
  axisOf,
  cameraTruth,
  conditioned,
  truths,
  type Invocation,
} from './harness.js'

test.use({ serviceDevices: DEVICES })

test.skip(process.env.TETERA_BASELINE !== '1', 'the baseline runs only with TETERA_BASELINE=1')

/** A run's record, with the times the service gives it, local, to the microsecond. */
interface Timed extends Invocation {
  timeStarted: string | null
  timeCompleted: string | null
}

/** One measured run: what ran, and how long it took, s, as the service's record says. */
interface Took {
  what: string
  seconds: number
}

/** `action` of `thing` invoked with `input`, waited for within a run's bound, and timed. */
async function timed(
  service: Service,
  thing: string,
  action: string,
  input: unknown = null,
): Promise<Took> {
  const started = await fetch(`${service.url}${API_PREFIX}/${thing}/${action}`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(input),
  })
  expect(started.status, `${thing}/${action}: ${await started.clone().text()}`).toBe(201)
  let now = (await started.json()) as Timed
  await expect
    .poll(async () => {
      if (now.status === 'pending' || now.status === 'running') {
        const answer = await fetch(`${service.url}${API_PREFIX}/action_invocations/${now.id}`)
        now = (await answer.json()) as Timed
      }
      return now.status === 'completed' ? now.status : `${now.status}: ${JSON.stringify(now)}`
    }, A_RUN)
    .toBe('completed')
  // Both local, as the service renders them: their difference is the run's.
  const seconds = (Date.parse(now.timeCompleted ?? '') - Date.parse(now.timeStarted ?? '')) / 1_000
  return { what: `${thing}/${action}`, seconds }
}

test('each calibration’s time on the simulator, under Checkpoint C’s conditions', async ({
  service,
}, info) => {
  test.setTimeout(3_600_000)
  await conditioned(service)
  const took: Took[] = []
  const run = async (thing: string, action = 'run', input: unknown = { settings: {} }) => {
    took.push(await timed(service, thing, action, input))
  }
  const z = axisOf(await truths(service), 'z')

  // As the wizard runs them, in its order.
  await run('stage', 'move_relative', { x: 0, y: 0, z: 100 })
  await run('stage', 'move_relative', { x: 0, y: 0, z: -100 })
  await run('z_direction', 'run', { settings: { seen: z.reversed ? 'down' : 'up' } })
  await run('range_of_motion')
  await run('recentre')
  await run('stage', 'set_zero_position', null)
  await run('simulation', 'remove_sample', null)
  await run('camera_calibration')
  await run('illumination', 'set_led', { led_on: false })
  await run('dark')
  await run('illumination', 'set_led', { led_on: true })
  await run('simulation', 'load_sample', null)
  await run('autofocus')
  await run('camera_stage_mapping')

  // Each on its own, as Settings runs them, the slide taken off for the camera's.
  await run('simulation', 'remove_sample', null)
  for (const each of ['flat', 'white_balance', 'background_detection']) await run(each)
  await run('simulation', 'load_sample', null)

  // The colour matrix on the colour chart, its middle in the view's middle, by the truths.
  const sample = (kind: string) =>
    fetch(`${service.url}${API_PREFIX}/simulation/sample_type`, {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(kind),
    })
  await sample('colour_chart')
  await run('simulation', 'load_sample', null)
  const chart = (await truths(service)).target?.centre ?? { x: 0, y: 0 }
  const truly = (await cameraTruth(service)).stage
  await run('stage', 'move_relative', { x: chart.x - truly.x, y: chart.y - truly.y, z: 0 })
  await run('colour_matrix')
  await sample('blobs')
  await run('simulation', 'load_sample', null)

  // The backlash, and the stacks.
  await run('backlash')
  await run('z_stack', 'run', STACKS.z_stack)
  await run('smart_stack', 'run', STACKS.smart_stack)

  const server = serverMeasured()
  const system = await fetch(`${service.url}${API_PREFIX}/system/properties`)
  const { backend } = (await system.json()) as { backend: { name: string; why: string } }
  const on = backend.name === 'cuda' ? 'on the graphics card, by CUDA' : 'on the processor'
  const calibrations = took.filter((one) => !/^(stage|simulation|illumination)\//.test(one.what))
  const said = [
    `Each calibration’s time on the simulator under Checkpoint C’s conditions, measured ` +
      `${new Date().toISOString()} with ${server.path}, the ${server.profile} build, ` +
      `computing ${on} (${backend.why}), by ` +
      'e2e/checkpoint-c/baseline.spec.ts, as the service’s record of each run says it:',
    '',
    '| Run | Took, s |',
    '|---|---:|',
    ...calibrations.map((one) => `| \`${one.what}\` | ${one.seconds.toFixed(1)} |`),
    `| All of them | ${calibrations.reduce((sum, one) => sum + one.seconds, 0).toFixed(1)} |`,
    '',
  ].join('\n')
  console.log(said)
  await writeFile(info.outputPath('calibrations.md'), said)
  const out = process.env.TETERA_BASELINE_OUT
  if (out !== undefined && out !== '') {
    await mkdir(out, { recursive: true })
    await writeFile(join(out, `calibrations-${server.profile}.md`), said)
  }
})
