// grblHAL's simulator for Checkpoint B's third step (P2.19), after P0.06's launcher,
// `spikes/grbl-probe/src/sim.rs`: found where the owner unpacks it, in this checkout's
// spikes\grbl-probe\sim or, from a worktree under .claude\worktrees, the main checkout's; run as a
// raw telnet server on a port the system picks, `-p <port>`, in a folder of its own, where its
// output goes, its stdin kept open, as it reads hardware events there. The test talks to it
// straight only before the server connects, to set it up as a stage that needs homing at its
// start, as grblHAL's `$22` asks: then the alarm it raises as it starts again is the step's, and
// homing clears it. P2.07 starts its own the same way, and names the device's settings that say
// where it is.
import { spawn, type ChildProcess } from 'node:child_process'
import { createWriteStream, existsSync, readdirSync } from 'node:fs'
import { mkdir } from 'node:fs/promises'
import { createConnection, createServer } from 'node:net'
import { dirname, join } from 'node:path'
import { CHANGE, ROOT, expect, type DeviceSettings } from './harness.js'

/** Where the owner unpacks the simulator, from the repository's root (P0.06). Git ignores it. */
export const SIM = join('spikes', 'grbl-probe', 'sim')

/** The folders the simulator may be in: this checkout's, then the main checkout's. */
export function folders(root = ROOT): string[] {
  const found = [join(root, SIM)]
  const worktrees = dirname(root)
  if (worktrees.endsWith(join('.claude', 'worktrees'))) {
    found.push(join(dirname(dirname(worktrees)), SIM))
  }
  return found
}

/** The simulator: the first `.exe` that isn't the validator, in the first folder that has one. */
export function simulator(): string {
  for (const folder of folders()) {
    if (!existsSync(folder)) continue
    const exe = readdirSync(folder)
      .filter((name) => name.toLowerCase().endsWith('.exe'))
      .sort()
      .find((name) => !name.toLowerCase().includes('validator'))
    if (exe !== undefined) return join(folder, exe)
  }
  throw new Error(
    `no simulator in ${folders().join(' or ')}: the owner builds it with grblHAL's Web Builder ` +
      `(driver Simulator, board Windows) and unpacks it in ${SIM}`,
  )
}

/** A port the system picks, let go at once, for the simulator. */
export function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = createServer()
    server.once('error', reject)
    server.listen(0, '127.0.0.1', () => {
      const address = server.address()
      server.close(() =>
        resolve(typeof address === 'object' && address !== null ? address.port : 0),
      )
    })
  })
}

/** Whether something answers a connection to 127.0.0.1 at `port`: closed at once if so. */
function answers(port: number): Promise<boolean> {
  return new Promise((resolve) => {
    const socket = createConnection({ host: '127.0.0.1', port })
    socket.once('connect', () => {
      socket.destroy()
      resolve(true)
    })
    socket.once('error', () => resolve(false))
  })
}

/** The simulator running on a port, in a folder of its own. */
export class Simulator {
  readonly port: number
  readonly folder: string
  readonly #child: ChildProcess

  private constructor(port: number, folder: string, child: ChildProcess) {
    this.port = port
    this.folder = folder
    this.#child = child
  }

  /** `exe -p <port>` started in `folder`, on a port the system picks, once it takes a client. */
  static async start(exe: string, folder: string): Promise<Simulator> {
    await mkdir(folder, { recursive: true })
    const port = await freePort()
    const output = createWriteStream(join(folder, 'output.txt'), { flags: 'a' })
    const child = spawn(exe, ['-p', String(port)], {
      cwd: folder,
      // Kept open: with `-p`, the simulator reads hardware events from its stdin.
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true,
    })
    child.stdout?.pipe(output)
    child.stderr?.pipe(output)
    const sim = new Simulator(port, folder, child)
    await expect
      .poll(async () => {
        if (child.exitCode !== null) return `it ended with ${child.exitCode}`
        return (await answers(port)) ? 'listening' : 'not yet'
      }, CHANGE)
      .toBe('listening')
    return sim
  }

  /** Its process's ID. */
  get pid(): number | undefined {
    return this.#child.pid
  }

  /** Ends its process, if it runs, and waits until it has. */
  async stop(): Promise<void> {
    const child = this.#child
    if (child.exitCode !== null || child.signalCode !== null) return
    const exited = new Promise((done) => child.once('exit', done))
    child.kill()
    await exited
  }

  /** `lines` asked of it, as `askOn` asks them: only while no server is connected. */
  ask(lines: readonly string[]): Promise<Asked> {
    return askOn(this.port, lines)
  }
}

/** What the simulator answered: each line's `ok` or `error:N`, and every line heard, in order. */
export interface Asked {
  readonly answers: readonly string[]
  readonly heard: readonly string[]
}

/**
 * `lines` sent one by one to the simulator at `port`, on a connection of the test's own, each
 * answered `ok` or `error:N` before the next. Only while no server is connected, as the
 * simulator serves one client at a time (P0.06).
 *
 * - **A report first.** The simulator says what it says as it starts to its first client,
 *   whenever that connects: in a fresh folder, `error:7` before its welcome, as it has no
 *   settings yet. Bytes sent before it has started are answered after its welcome, so a `?` sent
 *   at once is answered by a report after all of that, and no answer is counted before it.
 * - **A report after the last answer,** to a `?` sent after it. A setting reaches the
 *   simulator's file only after its `ok`, and a kill within a millisecond of the `ok` can lose it
 *   or break the file (P0.06), so the simulator may be stopped once this returns.
 */
export async function askOn(port: number, lines: readonly string[]): Promise<Asked> {
  const socket = createConnection({ host: '127.0.0.1', port })
  const heard: string[] = []
  const answers: string[] = []
  let reports = 0
  let rest = ''
  socket.setEncoding('latin1')
  socket.on('data', (data: string) => {
    rest += data
    const parts = rest.split(/\r?\n/)
    rest = parts.pop() ?? ''
    for (const line of parts.map((part) => part.trim()).filter((part) => part !== '')) {
      heard.push(line)
      if (line.startsWith('<')) reports += 1
      else if (reports > 0 && (line === 'ok' || line.startsWith('error:'))) answers.push(line)
    }
  })
  await new Promise<void>((resolve, reject) => {
    socket.once('connect', resolve)
    socket.once('error', reject)
  })
  /** One `?` sent, and a report heard after it. */
  const reported = async (why: string): Promise<void> => {
    const before = reports
    socket.write('?')
    await expect.poll(() => reports, { ...CHANGE, message: why }).toBeGreaterThan(before)
  }
  try {
    await reported('a report, after what the simulator says as it starts')
    for (const [at, line] of lines.entries()) {
      socket.write(`${line}\n`)
      await expect
        .poll(() => answers.length, { ...CHANGE, message: `an answer to ${line}` })
        .toBeGreaterThan(at)
    }
    await reported('a report after the last answer, once its setting is kept')
  } finally {
    socket.destroy()
  }
  return { answers, heard }
}

/**
 * The simulator, set up as a stage that homes and needs homing at its start, `$22=5` (homing
 * on, bit 0; homing needed at the start, bit 2), then started again, in alarm, as a controller
 * that has lost its place is; on a port of its own each time, which `settings` then name.
 */
export async function inAlarmAtItsStart(folder: string): Promise<Simulator> {
  const exe = simulator()
  const first = await Simulator.start(exe, folder)
  try {
    // Answered, and a report after it: so the setting is kept when the simulator stops.
    const { answers, heard } = await first.ask(['$22=5'])
    expect(answers, `the simulator takes $22=5: ${heard.join(' | ')}`).toEqual(['ok'])
  } finally {
    await first.stop()
  }
  // Started again in the same folder, where it keeps its settings, as a power cycle would.
  return Simulator.start(exe, folder)
}

/**
 * The device's settings that name the simulator, as P2.07's provider `grbl` takes them (its
 * spec: a link, a serial port or a host and port). The names are P2.07's: this is the one place
 * that writes them.
 */
export const simulatorSettings = (sim: Simulator): DeviceSettings => ({
  values: { host: '127.0.0.1', port: sim.port },
})
