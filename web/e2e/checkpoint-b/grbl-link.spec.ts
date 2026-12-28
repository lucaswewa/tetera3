// How grbl.ts puts grblHAL's simulator in alarm before a server connects (Checkpoint B's third
// step, P2.19), on a fake of its own on a port the system picks, which speaks as the simulator
// spoke to this phase's tries: `error:7` and its welcome to its first client in a fresh folder; a
// report for each `?`; for the probe, `ALARM:5`, the probe's place and `ok` at its end; and for a
// reset, an empty line and the welcome, and the line that says it is locked. The fake holds the
// probe's answer, and then the reset's welcome, until the test lets each go, to see the talk wait
// for each: a reset while the stage moves alarms only sometimes on the simulator (P0.06). It opens
// no device, so it runs in every run.
import { createServer, type Socket } from 'node:net'
import { PROBE, alarmOn } from './grbl.js'
import { CHANGE, expect, test } from './harness.js'

/** grblHAL's welcome. */
const WELCOME = "GrblHAL 1.1f ['$' or '$HELP' for help]"

/** What the simulator says as it starts in a fresh folder: its settings unread, its welcome. */
const STARTED = ['error:7', '', WELCOME]

/** Reports, as the simulator answers `?` while still, and in alarm where the probe ended. */
const STILL = '<Idle|MPos:0.000,0.000,0.000|Bf:100,1023|FS:0,0>'
const ALARMED = '<Alarm|MPos:0.000,-5.000,0.000|Bf:100,1023|FS:0,0>'

/** What the simulator says at the probe's end, having met nothing. */
const PROBED = ['ALARM:5', '[PRB:0.000,-5.000,0.000:0]', 'ok']

/** The line it adds to its welcome after a reset in alarm. */
const LOCKED = "[MSG:'$H'|'$X' to unlock]"

/** The fake: what passed, in order, and what it holds, each let go in its turn. */
interface Fake {
  readonly port: number
  readonly passed: string[]
  letGo(): void
  close(): Promise<void>
}

async function fake(): Promise<Fake> {
  const passed: string[] = []
  const sockets: Socket[] = []
  const held: (() => void)[] = []
  let alarm = false
  const server = createServer((socket) => {
    sockets.push(socket)
    socket.setEncoding('latin1')
    const say = (lines: readonly string[]) =>
      socket.write(lines.map((line) => `${line}\r\n`).join(''))
    say(STARTED)
    let rest = ''
    socket.on('data', (data: string) => {
      rest += data
      for (;;) {
        if (rest.startsWith('?')) {
          rest = rest.slice(1)
          passed.push('?')
          say([alarm ? ALARMED : STILL])
          continue
        }
        if (rest.startsWith('\x18')) {
          rest = rest.slice(1)
          passed.push('0x18')
          held.push(() => say(['', WELCOME, ...(alarm ? [LOCKED] : [])]))
          continue
        }
        const end = rest.indexOf('\n')
        if (end < 0) break
        const line = rest.slice(0, end).trim()
        rest = rest.slice(end + 1)
        passed.push(line)
        if (line.includes('G38.2')) {
          held.push(() => {
            alarm = true
            say(PROBED)
            passed.push('ok')
          })
        } else {
          say(['ok'])
          passed.push('ok')
        }
      }
    })
    socket.on('close', () => passed.push('closed'))
  })
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  const address = server.address()
  return {
    port: typeof address === 'object' && address !== null ? address.port : 0,
    passed,
    letGo: () => held.shift()?.(),
    close: () =>
      new Promise((done) => {
        for (const socket of sockets) socket.destroy()
        server.close(() => done())
      }),
  }
}

test.describe('step 3, the simulator put in alarm before the server connects, on a fake', () => {
  test('the reset waits for the probe’s own answer, not a fresh folder’s error:7, and the last report for its welcome', async () => {
    const controller = await fake()
    try {
      let done = false
      const alarmed = alarmOn(controller.port).finally(() => {
        done = true
      })
      // A report first, then the probe, whose answer is held: no reset before it.
      await expect.poll(() => controller.passed.join(' '), CHANGE).toBe(`? ${PROBE}`)
      expect(done, 'the talk waits for the probe’s answer').toBe(false)
      controller.letGo()
      // The probe answered, and the reset, whose welcome is held: no `?` before it.
      await expect.poll(() => controller.passed.join(' '), CHANGE).toBe(`? ${PROBE} ok 0x18`)
      expect(done, 'the talk waits for the reset’s welcome').toBe(false)
      controller.letGo()
      const { answer, heard, report } = await alarmed
      expect(answer).toBe('ok')
      expect(report).toBe(ALARMED)
      expect(heard).toEqual([STARTED[0], WELCOME, STILL, ...PROBED, WELCOME, LOCKED, ALARMED])
      await expect
        .poll(() => controller.passed.join(' '), CHANGE)
        .toBe(`? ${PROBE} ok 0x18 ? closed`)
    } finally {
      await controller.close()
    }
  })
})
