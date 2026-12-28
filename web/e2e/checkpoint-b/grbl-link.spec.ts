// How grbl.ts talks with grblHAL's simulator before a server connects (Checkpoint B's third step,
// P2.19), on a fake of its own on a port the system picks, which speaks as P0.06 found the
// simulator speak: `error:7` and its welcome to its first client in a fresh folder, a report for
// each `?`, and `ok` for each line. A setting reaches the simulator's file just after its `ok`,
// so the talk ends only once a `?` sent after the `ok` is answered: the fake holds that report
// until the test lets it go, to see the talk wait for it. It opens no device, so it runs in every
// run.
import { createServer, type Socket } from 'node:net'
import { askOn } from './grbl.js'
import { CHANGE, expect, test } from './harness.js'

/** What the simulator says as it starts in a fresh folder: its settings unread, its welcome. */
const STARTED = ['error:7', '', "GrblHAL 1.1f ['$' or '$HELP' for help]"]

/** A report, as the simulator answers `?` while still. */
const REPORT = '<Idle|MPos:0.000,0.000,0.000|Bf:100,1023|FS:0,0>'

/** The fake: what passed, in order, and the report after a line's `ok`, held until let go. */
interface Fake {
  readonly port: number
  readonly passed: string[]
  letGo(): void
  close(): Promise<void>
}

async function fake(): Promise<Fake> {
  const passed: string[] = []
  const sockets: Socket[] = []
  let held: (() => void) | undefined
  let answered = false
  const server = createServer((socket) => {
    sockets.push(socket)
    socket.setEncoding('latin1')
    socket.write(STARTED.map((line) => `${line}\r\n`).join(''))
    let rest = ''
    socket.on('data', (data: string) => {
      rest += data
      for (;;) {
        if (rest.startsWith('?')) {
          rest = rest.slice(1)
          passed.push('?')
          const report = () => socket.write(`${REPORT}\r\n`)
          if (answered) held = report
          else report()
          continue
        }
        const end = rest.indexOf('\n')
        if (end < 0) break
        passed.push(rest.slice(0, end).trim())
        rest = rest.slice(end + 1)
        socket.write('ok\r\n')
        passed.push('ok')
        answered = true
      }
    })
    socket.on('close', () => passed.push('closed'))
  })
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  const address = server.address()
  return {
    port: typeof address === 'object' && address !== null ? address.port : 0,
    passed,
    letGo: () => held?.(),
    close: () =>
      new Promise((done) => {
        for (const socket of sockets) socket.destroy()
        server.close(() => done())
      }),
  }
}

test.describe('step 3, the simulator set up before the server connects, on a fake', () => {
  test('a setting’s own ok is its answer, not a fresh folder’s error:7, and the talk ends once it is kept', async () => {
    const controller = await fake()
    try {
      let done = false
      const asked = askOn(controller.port, ['$22=5']).finally(() => {
        done = true
      })
      // A report first; the setting, answered; and a `?` after its `ok`, whose report is held.
      await expect.poll(() => controller.passed.join(' '), CHANGE).toBe('? $22=5 ok ?')
      expect(done, 'the talk waits for the report after the ok').toBe(false)
      controller.letGo()
      const { answers, heard } = await asked
      expect(answers).toEqual(['ok'])
      expect(heard).toEqual([STARTED[0], STARTED[2], REPORT, 'ok', REPORT])
      await expect.poll(() => controller.passed.at(-1), CHANGE).toBe('closed')
    } finally {
      await controller.close()
    }
  })
})
