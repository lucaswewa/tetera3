// The jogs' sender: one jog on its way at a time, each sent once the one before it has ended; the
// latest asked for meanwhile waiting in place of any before it, a stop too; a failure told, with
// the next still sent, and each jog that runs told too; and whether one is on its way.
import { describe, expect, it } from 'vitest'
import { JogSender, STOP, type JogRequest } from './sender'

/** A sender whose jogs end as the test says, and what it ran and told. */
function sender() {
  const ran: JogRequest[] = []
  const told: string[] = []
  const busy: boolean[] = []
  const ends: { resolve: () => void; reject: (error: Error) => void }[] = []
  const jogs = new JogSender({
    run: (jog) => {
      ran.push(jog)
      return new Promise<void>((resolve, reject) => ends.push({ resolve, reject }))
    },
    failed: (error) => told.push(`failed: ${(error as Error).message}`),
    ran: () => told.push('ran'),
    busy: (sending) => busy.push(sending),
  })
  /** The jog on its way ended; then the next has been sent, if one waits. */
  const end = async (error?: Error) => {
    const next = ends.shift()
    if (error === undefined) next?.resolve()
    else next?.reject(error)
    for (let turn = 0; turn < 5; turn += 1) await Promise.resolve()
  }
  return { jogs, ran, told, busy, end }
}

const by = (x: number): JogRequest => ({ x, y: 0, z: 0, stop: false })

describe('the jogs’ sender', () => {
  it('sends a jog at once, and the next once it has ended', async () => {
    const { jogs, ran, told, end } = sender()
    jogs.jog({ x: 1, y: 0, z: 0 })
    expect(ran).toEqual([by(1)])
    expect(jogs.sending).toBe(true)
    jogs.jog({ x: 2, y: 0, z: 0 })
    expect(ran).toEqual([by(1)])
    await end()
    expect(ran).toEqual([by(1), by(2)])
    await end()
    expect(told).toEqual(['ran', 'ran'])
    expect(jogs.sending).toBe(false)
  })

  it('sends only the latest asked for while one is on its way, a stop too', async () => {
    const { jogs, ran, end } = sender()
    jogs.jog({ x: 1, y: 0, z: 0 })
    jogs.jog({ x: 2, y: 0, z: 0 })
    jogs.jog({ x: 3, y: 0, z: 0 })
    await end()
    expect(ran).toEqual([by(1), by(3)])
    jogs.jog({ x: 4, y: 0, z: 0 })
    jogs.stop()
    await end()
    await end()
    expect(ran).toEqual([by(1), by(3), STOP])
  })

  it('tells when a jog comes to be on its way, and when none is, a stop after it too', async () => {
    const { jogs, ran, busy, end } = sender()
    jogs.jog({ x: 1, y: 0, z: 0 })
    expect(busy).toEqual([true])
    jogs.stop()
    await end()
    expect(ran).toEqual([by(1), STOP])
    expect(busy, 'the stop on its way after the jog').toEqual([true])
    await end()
    expect(busy).toEqual([true, false])
    jogs.jog({ x: 2, y: 0, z: 0 })
    await end()
    expect(busy).toEqual([true, false, true, false])
  })

  it('tells why a jog failed, and still sends the next', async () => {
    const { jogs, ran, told, end } = sender()
    jogs.jog({ x: 1, y: 0, z: 0 })
    jogs.jog({ x: 2, y: 0, z: 0 })
    await end(new Error('the stage is homing'))
    expect(ran).toEqual([by(1), by(2)])
    await end()
    expect(told).toEqual(['failed: the stage is homing', 'ran'])
  })
})
