// grblHAL's simulator for Checkpoint B's third step (P2.19), after P0.06's launcher,
// `spikes/grbl-probe/src/sim.rs`: found where the owner unpacks it, in this checkout's
// spikes\grbl-probe\sim or, from a worktree under .claude\worktrees, the main checkout's; run as a
// raw telnet server on a port the system picks, `-p <port>`, in a folder of its own, where its
// output goes, its stdin kept open, as it reads hardware events there; its welcome taken as its
// first client, as P2.07's launcher takes it, so that the server's stage connects as the next. As
// built, homing off, it starts still. The test talks to it straight only before the server
// connects, to put it in alarm for the step's alarm, as the script's step 3 does: a probe that
// never touches, as nothing closes the simulator's probe input, then a reset, which keeps the alarm
// (grbl.spec.ts). P2.07 starts its own the same way, and names the device's settings that say where
// it is.
import { spawn, type ChildProcess } from 'node:child_process'
import { createWriteStream, existsSync, readdirSync } from 'node:fs'
import { mkdir } from 'node:fs/promises'
import { createConnection, createServer, type Socket } from 'node:net'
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

/** Whether something takes a connection at 127.0.0.1 `port`: closed at once if so. */
function listening(port: number): Promise<boolean> {
  return new Promise((resolve) => {
    const socket = createConnection({ host: '127.0.0.1', port })
    socket.once('connect', () => {
      socket.destroy()
      resolve(true)
    })
    socket.once('error', () => resolve(false))
  })
}

/** A connection of the test's own to the simulator, what it says kept a line at a time. */
class Talk {
  /** Every line heard, trimmed, blank lines left out. */
  readonly heard: string[] = []
  #closed = false
  readonly #socket: Socket

  private constructor(socket: Socket) {
    this.#socket = socket
    let rest = ''
    socket.setEncoding('latin1')
    socket.on('data', (data: string) => {
      rest += data
      const parts = rest.split(/\r?\n/)
      rest = parts.pop() ?? ''
      for (const line of parts.map((part) => part.trim()).filter((part) => part !== '')) {
        this.heard.push(line)
      }
    })
    socket.on('close', () => {
      this.#closed = true
    })
  }

  /** Connected to 127.0.0.1 `port`; refused if nothing listens there. */
  static async to(port: number): Promise<Talk> {
    const socket = createConnection({ host: '127.0.0.1', port })
    const talk = new Talk(socket)
    await new Promise<void>((resolve, reject) => {
      socket.once('connect', resolve)
      socket.once('error', reject)
    })
    return talk
  }

  /** Whether the simulator has closed it. */
  get closed(): boolean {
    return this.#closed
  }

  /** `text` sent as it is. */
  send(text: string): void {
    this.#socket.write(text)
  }

  /** Closed, from this end. */
  end(): void {
    this.#socket.destroy()
  }
}

/** grblHAL's welcome, its first line once started: `GrblHAL 1.1f ['$' or '$HELP' for help]`. */
const WELCOME = /^Grbl(HAL)? \S+ \[/

/**
 * The simulator's welcome taken at `port`, as its first client, then let go, as P2.07's launcher
 * takes it (`crates/tetera-grbl/tests/common/sim.rs`): only the first client gets it, after
 * `error:7` in a fresh folder, and the next is served once that one has closed. Until it has
 * started, nothing takes a connection: `exited` says if it ended meanwhile.
 */
async function welcomed(port: number, exited: () => string | undefined): Promise<void> {
  let talk: Talk | undefined
  await expect
    .poll(
      async () => {
        talk = await Talk.to(port).catch(() => undefined)
        return talk !== undefined ? 'listening' : (exited() ?? 'not yet')
      },
      { ...CHANGE, message: `the simulator takes a connection on ${port}` },
    )
    .toBe('listening')
  const first = talk as Talk
  try {
    await expect
      .poll(
        () => {
          if (first.heard.some((line) => WELCOME.test(line))) return 'welcomed'
          const said = first.heard.join(' | ')
          return first.closed ? `closed, having said: ${said}` : `waiting, having said: ${said}`
        },
        { ...CHANGE, message: 'the simulator’s welcome, to its first client' },
      )
      .toBe('welcomed')
  } finally {
    first.end()
  }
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

  /** `exe -p <port>` started in `folder`, on a port the system picks, its welcome taken. */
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
    await welcomed(port, () =>
      child.exitCode !== null ? `it ended with ${child.exitCode}` : undefined,
    )
    return sim
  }

  /** Its process's ID. */
  get pid(): number | undefined {
    return this.#child.pid
  }

  /** Ends its process, if it runs, and waits until it has, and nothing takes its port. */
  async stop(): Promise<void> {
    const child = this.#child
    if (child.exitCode === null && child.signalCode === null) {
      const exited = new Promise((done) => child.once('exit', done))
      child.kill()
      await exited
    }
    await expect
      .poll(() => listening(this.port), { ...CHANGE, message: `${this.port} let go` })
      .toBe(false)
  }
}

/**
 * The simulator as built, homing off (`$22=0`), started in `folder`, fresh: it starts still,
 * at 0, 0, 0, its travel from 0 towards minus, 200 mm along each axis (P2.07).
 */
export function asBuilt(folder: string): Promise<Simulator> {
  return Simulator.start(simulator(), folder)
}

/** The probe that puts the simulator in alarm: 5 mm towards minus along y, from where it stands. */
export const PROBE = 'G91 G38.2 Y-5 F500'

/** The reset after it, a byte of its own, which no `ok` answers. */
const RESET = '\x18'

/**
 * What the simulator said as it went into alarm: the probe's answer, every line, its last report.
 */
export interface Alarmed {
  readonly answer: string
  readonly heard: readonly string[]
  readonly report: string
}

/**
 * The simulator at `port` put in alarm, on a connection of the test's own, as the script's step 3
 * puts it: only while no server is connected, as the simulator serves one client at a time
 * (P0.06).
 *
 * - **A report first.** To its first client, whenever that connects, the simulator says what it
 *   says as it starts: in a fresh folder, `error:7` before its welcome, as it has no settings yet.
 *   `Simulator.start` takes that, but a client of the owner's may be first. Bytes sent before it
 *   has started are answered after its welcome, so a `?` sent at once is answered by a report
 *   after all of that, and nothing before that report is counted.
 * - **The probe,** `PROBE`, which never touches, as nothing closes the simulator's probe input: at
 *   its end, 5 mm on, `ALARM:5`, then the line's `ok`. A reset while the stage moves alarms only
 *   sometimes on the simulator (P0.06), so the probe's answer is waited for first.
 * - **A reset** after it: the alarm and the position kept, and the modes the probe's line set,
 *   `G91` and `G38.2`, back to those the simulator starts with, so that the server meets it as
 *   built, but in alarm. Then its welcome, and a report after that.
 */
export async function alarmOn(port: number): Promise<Alarmed> {
  const talk = await Talk.to(port)
  const reports = () => talk.heard.filter((line) => line.startsWith('<'))
  /** What it has said since its first report: none of what it says as it starts. */
  const since = () => {
    const first = talk.heard.findIndex((line) => line.startsWith('<'))
    return first < 0 ? [] : talk.heard.slice(first + 1)
  }
  const answers = () => since().filter((line) => line === 'ok' || line.startsWith('error:'))
  /** One `?` sent, and a report heard after it: the latest. */
  const reported = async (why: string): Promise<string> => {
    const before = reports().length
    talk.send('?')
    await expect.poll(() => reports().length, { ...CHANGE, message: why }).toBeGreaterThan(before)
    return reports().at(-1) ?? ''
  }
  try {
    await reported('a report, after what the simulator says as it starts')
    talk.send(`${PROBE}\n`)
    await expect
      .poll(() => answers().length, { ...CHANGE, message: `an answer to ${PROBE}, at its end` })
      .toBeGreaterThan(0)
    talk.send(RESET)
    await expect
      .poll(() => since().filter((line) => WELCOME.test(line)).length, {
        ...CHANGE,
        message: 'the welcome after the reset',
      })
      .toBeGreaterThan(0)
    const report = await reported('a report after the reset')
    return { answer: answers()[0] ?? '', heard: [...talk.heard], report }
  } finally {
    talk.end()
  }
}

/**
 * The simulator as built, started in `folder`, then put in alarm by `alarmOn`: `ALARM:5`, at 0,
 * −5, 0 mm, its homing still off, as the script's step 3 leaves it for the server. Stopped if it
 * isn't, so that a failed setup leaves no simulator running.
 */
export async function inAlarm(folder: string): Promise<Simulator> {
  const sim = await asBuilt(folder)
  try {
    const { answer, heard, report } = await alarmOn(sim.port)
    const said = heard.join(' | ')
    expect(answer, `the probe's answer: ${said}`).toBe('ok')
    expect(heard, `the probe's alarm: ${said}`).toContain('ALARM:5')
    expect(report, `in alarm after the reset: ${said}`).toMatch(
      /^<Alarm\|MPos:0\.000,-5\.000,0\.000\|/,
    )
  } catch (error) {
    await sim.stop()
    throw error
  }
  return sim
}

/**
 * The device's settings that name the simulator, as P2.07's provider `grbl` takes them (its
 * spec: a link, a serial port or a host and port). The names are P2.07's: this is the one place
 * that writes them.
 */
export const simulatorSettings = (sim: Simulator): DeviceSettings => ({
  values: { host: '127.0.0.1', port: sim.port },
})
