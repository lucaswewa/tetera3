// The writes not yet done: an action waits for each change held back, and each write on its way.
// The first case is ported from microscope's tests/unit/server-ui/writes.spec.ts.
import { describe, expect, it } from 'vitest'
import { holdBack, settled, track } from './writes'

describe('the writes', () => {
  it('settle once every tracked write is done, refused ones too (microscope’s case)', async () => {
    let finish: () => void = () => undefined
    const first = track(new Promise<void>((resolve) => (finish = resolve)))
    const refused = track(Promise.reject(new Error('refused')))
    refused.catch(() => undefined)
    let done = false
    const waiting = settled().then(() => (done = true))
    await Promise.resolve()
    expect(done).toBe(false)
    // One started while it waits is waited for too.
    let later: () => void = () => undefined
    track(new Promise<void>((resolve) => (later = resolve)))
    finish()
    await first
    await new Promise((resolve) => setTimeout(resolve))
    expect(done).toBe(false)
    later()
    await waiting
    expect(done).toBe(true)
    await settled()
  })

  it('send each change held back first, and wait for the write it starts', async () => {
    let written: () => void = () => undefined
    const sent: string[] = []
    const release = holdBack(() => {
      sent.push('exposure')
      track(new Promise<void>((resolve) => (written = resolve)))
    })
    let done = false
    const waiting = settled().then(() => (done = true))
    expect(sent).toEqual(['exposure'])
    await new Promise((resolve) => setTimeout(resolve))
    expect(done).toBe(false)
    written()
    await waiting
    release()
    await settled()
    expect(sent, 'once let go, it is sent no more').toEqual(['exposure'])
  })
})
