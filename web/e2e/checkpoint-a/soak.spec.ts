// The checkpoint's soak (P1.30): live view, jogging and captures for 30 minutes on the laptop, with
// the camera disconnected by the simulator and brought back, by `camera_reconnect` and by `clear`
// in turn; and nothing grows. It runs only with TETERA_SOAK=1, never in the gates, for
// TETERA_SOAK_MINUTES (30 unless set), against the server on the simulated devices serving the
// built app itself, as the checkpoint's script runs it: `npm run build` first.
//
// The page stays on Control, live, while the stage jogs: a tap of a key, a press of the D-pad, a
// key held and let go, and the focus keys, each waited for until the stage is still where the
// page says it is, and back: the held key by Move to, and once a minute by Move home and its
// confirmation. It captures every 30 s, and the camera is disconnected every 5 minutes. Every
// 30 s it looks, from outside each: at the server's process, its private memory, working set,
// handles and threads; at the page, its heap after a collection, its nodes and its listeners;
// and at the data root, which should grow by the captures' datasets alone.
//
// Nothing grows, judged after the run's first sixth, the warm-up: the median of the next sixth,
// early, against the median of the last, late, each within a margin said below. What it saw goes
// to the test's output, and to the file TETERA_SOAK_OUT names, if it names one, with every look
// beside it as CSV.
import { execFile } from 'node:child_process'
import { readdir, stat, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { promisify } from 'node:util'
import type { CDPSession, Page } from '@playwright/test'
import {
  CHANGE,
  FIRST_LOAD,
  SIMULATED,
  atOrigin,
  axis,
  button,
  expect,
  indicator,
  invoke,
  live,
  part,
  servingTheApp,
  stopped,
  test,
  type Service,
} from './checkpoint.js'
import { USE, capturedName, pad } from './steps.js'

test.use({ ...USE, serviceDevices: SIMULATED })

const MINUTES = Number(process.env.TETERA_SOAK_MINUTES ?? '30')
const MINUTE = 60_000
/** How often it looks, and captures, and how often the camera goes, ms of the run's clock. */
const LOOK_EVERY = 30_000
const CAPTURE_EVERY = 30_000
const OUTAGE_EVERY = 5 * MINUTE
/** How often a held key comes back by Move home's confirmation, a dialog, ms. */
const DIALOG_EVERY = MINUTE

const run = promisify(execFile)

/** What PowerShell says to `script`. */
async function powershell(script: string): Promise<string> {
  const { stdout } = await run(
    'powershell',
    ['-NoProfile', '-NonInteractive', '-Command', script],
    {
      windowsHide: true,
    },
  )
  return stdout.trim()
}

/** The server's process: the one listening on its port. */
async function serverProcess(service: Service): Promise<number> {
  const said = await powershell(
    `(Get-NetTCPConnection -LocalPort ${service.port} -State Listen | Select-Object -First 1).OwningProcess`,
  )
  const pid = Number(said)
  expect(pid, `the process listening on ${service.port}`).toBeGreaterThan(0)
  return pid
}

/** What Windows says of process `pid`, read from outside it. */
async function processSaid(pid: number) {
  const said = await powershell(
    `$p = Get-Process -Id ${pid}; @{ private = $p.PrivateMemorySize64; working = $p.WorkingSet64; ` +
      `handles = $p.HandleCount; threads = $p.Threads.Count } | ConvertTo-Json -Compress`,
  )
  return JSON.parse(said) as { private: number; working: number; handles: number; threads: number }
}

/** The GPU's memory in use, MiB, by everything on it: Windows gives no process's own. */
async function gpuMemory(): Promise<number | undefined> {
  try {
    const { stdout } = await run(
      'nvidia-smi',
      ['--query-gpu=memory.used', '--format=csv,noheader,nounits'],
      { windowsHide: true },
    )
    const used = Number(stdout.trim().split(/\r?\n/)[0])
    return Number.isFinite(used) ? used : undefined
  } catch {
    return undefined
  }
}

/** The page's heap after a collection, its nodes, those in its document, and its listeners. */
async function pageSaid(page: Page, cdp: CDPSession) {
  await cdp.send('HeapProfiler.collectGarbage')
  const { metrics } = await cdp.send('Performance.getMetrics')
  const metric = (name: string) => metrics.find((one) => one.name === name)?.value ?? Number.NaN
  return {
    heap: metric('JSHeapUsedSize'),
    nodes: metric('Nodes'),
    inDocument: (await page.evaluate('document.getElementsByTagName("*").length')) as number,
    listeners: metric('JSEventListeners'),
  }
}

/** The bytes in the files under `folder`. */
async function bytesUnder(folder: string): Promise<number> {
  let bytes = 0
  for (const entry of await readdir(folder, { withFileTypes: true })) {
    const path = join(folder, entry.name)
    bytes += entry.isDirectory() ? await bytesUnder(path) : (await stat(path)).size
  }
  return bytes
}

/** The bytes under the data root, and under its datasets' folders, and how many datasets. */
async function dataSaid(root: string) {
  const total = await bytesUnder(root)
  let [datasets, count] = [0, 0]
  // datasets/<project>/<dataset>/, beside the store's own datasets/.tetera/.
  const projects = join(root, 'datasets')
  for (const project of await readdir(projects, { withFileTypes: true })) {
    if (!project.isDirectory() || project.name.startsWith('.')) continue
    for (const dataset of await readdir(join(projects, project.name), { withFileTypes: true })) {
      if (!dataset.isDirectory()) continue
      count += 1
      datasets += await bytesUnder(join(projects, project.name, dataset.name))
    }
  }
  return { total, datasets, count }
}

/** What the page keeps detached from its document, by element, from a heap snapshot. */
async function detachedKept(cdp: CDPSession): Promise<string[]> {
  const chunks: string[] = []
  const take = ({ chunk }: { chunk: string }) => void chunks.push(chunk)
  cdp.on('HeapProfiler.addHeapSnapshotChunk', take)
  await cdp.send('HeapProfiler.takeHeapSnapshot', { reportProgress: false })
  cdp.off('HeapProfiler.addHeapSnapshotChunk', take)
  const snapshot = JSON.parse(chunks.join('')) as {
    snapshot: { meta: { node_fields: string[] } }
    nodes: number[]
    strings: string[]
  }
  const fields = snapshot.snapshot.meta.node_fields
  const [width, name, detached] = [
    fields.length,
    fields.indexOf('name'),
    fields.indexOf('detachedness'),
  ]
  const counted = new Map<string, number>()
  for (let at = 0; at < snapshot.nodes.length; at += width) {
    // 2: detached, in V8's snapshots.
    if (snapshot.nodes[at + detached] !== 2) continue
    const label = snapshot.strings[snapshot.nodes[at + name] ?? 0] ?? ''
    if (label.startsWith('<')) counted.set(label, (counted.get(label) ?? 0) + 1)
  }
  return [...counted]
    .sort((a, b) => b[1] - a[1])
    .slice(0, 6)
    .map(([label, count]) => `${count} × \`${label.slice(0, 90)}\``)
}

/** One look, at `minute` of the run. */
interface Look {
  minute: number
  private: number
  working: number
  handles: number
  threads: number
  gpu: number | undefined
  heap: number
  nodes: number
  inDocument: number
  listeners: number
  data: number
  datasets: number
  count: number
}

const MIB = 1024 * 1024

/** What is judged, and the margin by which late may exceed early before it is said to grow. */
const JUDGED: readonly {
  key: keyof Look
  label: string
  unit: string
  scale: number
  margin: (early: number) => number
}[] = [
  {
    key: 'private',
    label: 'The server’s private memory',
    unit: 'MiB',
    scale: MIB,
    margin: (e) => Math.max(32 * MIB, 0.1 * e),
  },
  {
    key: 'handles',
    label: 'The server’s handles',
    unit: '',
    scale: 1,
    margin: (e) => Math.max(50, 0.05 * e),
  },
  { key: 'threads', label: 'The server’s threads', unit: '', scale: 1, margin: () => 2 },
  {
    key: 'heap',
    label: 'The page’s heap, after a collection',
    unit: 'MiB',
    scale: MIB,
    margin: (e) => Math.max(2 * MIB, 0.2 * e),
  },
  {
    key: 'nodes',
    label: 'The page’s nodes',
    unit: '',
    scale: 1,
    margin: (e) => Math.max(100, 0.1 * e),
  },
  {
    key: 'inDocument',
    label: 'The elements in the page’s document',
    unit: '',
    scale: 1,
    margin: (e) => Math.max(50, 0.1 * e),
  },
  {
    key: 'listeners',
    label: 'The page’s listeners',
    unit: '',
    scale: 1,
    margin: (e) => Math.max(20, 0.1 * e),
  },
]

/** The page's own figures, among those judged. */
const PAGE = { heap: true, nodes: true, inDocument: true, listeners: true } as const

/** The median of `values`. */
function median(values: readonly number[]): number {
  const sorted = [...values].sort((a, b) => a - b)
  const half = Math.floor(sorted.length / 2)
  return sorted.length % 2 === 1
    ? (sorted[half] as number)
    : ((sorted[half - 1] as number) + (sorted[half] as number)) / 2
}

/** How much `value` grows an hour, by least squares over `looks`. */
function slope(looks: readonly Look[], value: (look: Look) => number): number {
  const n = looks.length
  const mx = looks.reduce((sum, look) => sum + look.minute, 0) / n
  const my = looks.reduce((sum, look) => sum + value(look), 0) / n
  const sxy = looks.reduce((sum, look) => sum + (look.minute - mx) * (value(look) - my), 0)
  const sxx = looks.reduce((sum, look) => sum + (look.minute - mx) ** 2, 0)
  return sxx === 0 ? 0 : (sxy / sxx) * 60
}

const shown = (value: number, scale: number) =>
  scale === 1 ? String(Math.round(value)) : (value / scale).toFixed(1)

/** Where the Control tab's line says the stage is along x, µm. */
async function shownX(page: Page): Promise<number> {
  const text = (await axis(page, 'x').textContent()) ?? ''
  return Number(text.replace('x', '').replace('\u2212', '-').trim())
}

/**
 * A jog of the kind `cycle` names, waited for until the stage is still and shown where it is,
 * and back to the origin. A held key comes back by Move home's confirmation when `dialog` says
 * so, and otherwise by Move to.
 */
async function jog(page: Page, service: Service, cycle: number, dialog: boolean) {
  const where = part(page, 'Stage')
  switch (cycle % 4) {
    case 0:
      // A tap of a key there, and of the other back.
      await page.keyboard.press('ArrowRight')
      await expect(axis(page, 'x')).toHaveText('x 100.0', CHANGE)
      await stopped(page, service)
      await page.keyboard.press('ArrowLeft')
      await expect(axis(page, 'x')).toHaveText('x 0.0', CHANGE)
      break
    case 1:
      // The D-pad's buttons, pressed.
      await button(pad(page), 'Move down').click()
      await expect(axis(page, 'y')).toHaveText('y 100.0', CHANGE)
      await stopped(page, service)
      await button(pad(page), 'Move up').click()
      await expect(axis(page, 'y')).toHaveText('y 0.0', CHANGE)
      break
    case 2: {
      // A key held until the stage has gone 300 µm, and let go.
      await page.keyboard.down('ArrowLeft')
      await expect.poll(() => shownX(page), CHANGE).toBeLessThanOrEqual(-300)
      await page.keyboard.up('ArrowLeft')
      await stopped(page, service)
      if (dialog) {
        await button(where, 'Move home').click()
        await button(page.getByRole('dialog', { name: 'Move to (0, 0, 0)?' }), 'Move home').click()
      } else {
        // Each field, as it may hold where the stage was when it was last filled in.
        for (const name of ['x', 'y', 'z']) {
          await where.getByRole('spinbutton', { name, exact: true }).fill('0')
        }
        await button(where, 'Move').click()
      }
      await atOrigin(page)
      break
    }
    default:
      // The focus, up and back down.
      await page.keyboard.press('PageUp')
      await expect(axis(page, 'z')).toHaveText('z 5.0', CHANGE)
      await stopped(page, service)
      await page.keyboard.press('PageDown')
      await expect(axis(page, 'z')).toHaveText('z 0.0', CHANGE)
  }
  await stopped(page, service)
}

/** A capture from the Capture panel, kept in the Gallery. */
async function capture(page: Page) {
  await button(part(page, 'Capture'), 'Capture').click()
  await capturedName(page)
}

/** The camera disconnected by the simulator, then brought back by `back`. */
async function outage(page: Page, service: Service, back: 'camera_reconnect' | 'clear') {
  await invoke(service, 'simulation', 'inject', { fault: 'camera_disconnect' })
  await expect(indicator(page)).toHaveAttribute('data-level', 'degraded', CHANGE)
  if (back === 'clear') await invoke(service, 'simulation', 'clear')
  else await invoke(service, 'simulation', 'inject', { fault: 'camera_reconnect' })
  await expect(indicator(page)).toHaveAttribute('data-level', 'healthy', CHANGE)
  await live(page, 5)
}

test('the soak: live view, jogging, captures and the camera gone and back, and nothing grows', async ({
  page,
  service,
}, info) => {
  test.skip(process.env.TETERA_SOAK !== '1', 'the soak runs only with TETERA_SOAK=1')
  test.setTimeout(MINUTES * MINUTE + 10 * MINUTE)
  await servingTheApp(service)
  await page.goto(`${service.url}/#/control`)
  await live(page, 5, FIRST_LOAD)
  await stopped(page, service)
  const pid = await serverProcess(service)
  const cdp = await page.context().newCDPSession(page)
  await cdp.send('Performance.enable')

  const looks: Look[] = []
  const begun = Date.now()
  const minute = () => (Date.now() - begun) / MINUTE
  async function look() {
    const [server, gpu, inPage, data] = [
      await processSaid(pid),
      await gpuMemory(),
      await pageSaid(page, cdp),
      await dataSaid(service.folder),
    ]
    looks.push({
      minute: minute(),
      ...server,
      gpu,
      ...inPage,
      data: data.total,
      datasets: data.datasets,
      count: data.count,
    })
  }

  const end = begun + MINUTES * MINUTE
  let [nextLook, nextCapture, nextDialog] = [begun, begun + CAPTURE_EVERY, begun]
  let nextOutage = begun + Math.min(OUTAGE_EVERY / 2, (MINUTES * MINUTE) / 3)
  const counted = { jogs: 0, captures: 0, outages: 0, dialogs: 0 }
  while (Date.now() < end) {
    if (Date.now() >= nextLook) {
      await look()
      nextLook += LOOK_EVERY
    }
    // Move home's confirmation, a dialog, once a minute, as a held key comes back.
    const dialog = counted.jogs % 4 === 2 && Date.now() >= nextDialog
    await jog(page, service, counted.jogs, dialog)
    if (dialog) {
      counted.dialogs += 1
      nextDialog += DIALOG_EVERY
    }
    counted.jogs += 1
    if (Date.now() >= nextCapture) {
      await capture(page)
      counted.captures += 1
      nextCapture += CAPTURE_EVERY
    }
    if (Date.now() >= nextOutage) {
      await outage(page, service, counted.outages % 2 === 0 ? 'camera_reconnect' : 'clear')
      counted.outages += 1
      nextOutage += OUTAGE_EVERY
    }
  }
  await look()

  // Judged: the warm-up's sixth left out, early is the next sixth, late the last.
  const span = looks.at(-1)?.minute ?? 0
  const early = looks.filter((one) => one.minute >= span / 6 && one.minute <= span / 3)
  const late = looks.filter((one) => one.minute >= (5 * span) / 6)
  const after = looks.filter((one) => one.minute >= span / 6)
  expect(early.length, 'looks early in the run').toBeGreaterThan(0)
  expect(late.length, 'looks late in the run').toBeGreaterThan(0)
  const first = looks[0] as Look
  const last = looks.at(-1) as Look
  const verdicts = JUDGED.map(({ key, label, unit, scale, margin }) => {
    const value = (one: Look) => one[key] as number
    const [e, l] = [median(early.map(value)), median(late.map(value))]
    const grows = l - e > margin(e)
    return {
      grows,
      row: `| ${label}${unit === '' ? '' : `, ${unit}`} | ${shown(value(first), scale)} | ${shown(e, scale)} | ${shown(l, scale)} | ${shown(margin(e), scale)} | ${shown(slope(after, value), scale)} | ${grows ? '**grows**' : 'steady'} |`,
    }
  })
  // The data root: what isn't the captures' datasets is the stores' indexes and the kernels.
  const other = (one: Look) => one.data - one.datasets
  const otherGrowth = other(last) - other(early[0] as Look)
  const dataGrows = otherGrowth > 16 * MIB
  const perDataset =
    last.count > first.count ? (last.datasets - first.datasets) / (last.count - first.count) : 0
  const gpu = looks.flatMap((one) => (one.gpu === undefined ? [] : [one.gpu]))
  // What a page that grows keeps, so that the record says what grows in it.
  const pageGrows = verdicts.some((one, index) => one.grows && (JUDGED[index]?.key ?? '') in PAGE)
  const kept = pageGrows ? await detachedKept(cdp) : []

  const said = [
    `The soak, ${MINUTES} minutes from ${new Date(begun).toISOString()}, by e2e/checkpoint-a/soak.spec.ts:`,
    `${counted.jogs} jogs, ${counted.dialogs} of them back by Move home and its confirmation, ${counted.captures} captures, and the camera disconnected ${counted.outages} times,`,
    `brought back by \`camera_reconnect\` ${Math.ceil(counted.outages / 2)} times and by \`clear\` ${Math.floor(counted.outages / 2)}.`,
    `${looks.length} looks, one every ${LOOK_EVERY / 1000} s. Early is minutes ${(span / 6).toFixed(1)} to ${(span / 3).toFixed(1)}, late ${((5 * span) / 6).toFixed(1)} to ${span.toFixed(1)}.`,
    '',
    '| Watched | At the start | Early, median | Late, median | Margin | Trend after the warm-up, an hour | Verdict |',
    '|---|---:|---:|---:|---:|---:|---|',
    ...verdicts.map((one) => one.row),
    `| The data root besides the datasets, MiB | ${shown(other(first), MIB)} | ${shown(other(early[0] as Look), MIB)} | ${shown(other(last), MIB)} | 16.0 | | ${dataGrows ? '**grows**' : 'steady'} |`,
    '',
    `The datasets: ${last.count - first.count} new, ${(perDataset / MIB).toFixed(2)} MiB each, ${((last.datasets - first.datasets) / MIB).toFixed(1)} MiB in all; the data root grew ${((last.data - first.data) / MIB).toFixed(1)} MiB.`,
    `The server's working set: ${shown(first.working, MIB)} MiB at the start, ${shown(median(late.map((one) => one.working)), MIB)} late.`,
    gpu.length > 0
      ? `The GPU's memory in use, by everything: ${Math.min(...gpu)} to ${Math.max(...gpu)} MiB.`
      : 'The GPU’s memory in use: not read, as nvidia-smi didn’t answer.',
    ...(kept.length > 0
      ? [
          '',
          'What the page keeps detached from its document at the end, by element, from a heap snapshot:',
          '',
          ...kept.map((one) => `- ${one}`),
        ]
      : []),
    '',
  ].join('\n')
  const csv = [
    'minute,private,working,handles,threads,gpu,heap,nodes,inDocument,listeners,data,datasets,count',
    ...looks.map((one) =>
      [
        one.minute.toFixed(2),
        one.private,
        one.working,
        one.handles,
        one.threads,
        one.gpu ?? '',
        one.heap,
        one.nodes,
        one.inDocument,
        one.listeners,
        one.data,
        one.datasets,
        one.count,
      ].join(','),
    ),
  ].join('\n')
  console.log(said)
  await writeFile(info.outputPath('soak.md'), said)
  await writeFile(info.outputPath('soak.csv'), csv)
  const out = process.env.TETERA_SOAK_OUT
  if (out !== undefined && out !== '') {
    await writeFile(out, said)
    await writeFile(out.replace(/(\.md)?$/, '.csv'), csv)
  }
  expect(
    verdicts.filter((one) => one.grows).map((one) => one.row),
    'what grows',
  ).toEqual([])
  expect(dataGrows, 'the data root grows beyond the datasets').toBe(false)
})
