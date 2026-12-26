// @vitest-environment node
// The service's token (ADR-0033), as the browser keeps it: read from its storage, given and
// forgotten there; wanted as the descriptions say, or as a call is refused; asked for, and waited
// for; and given, or forgotten, in another tab.
import { describe, expect, it } from 'vitest'
import { BEARER, NO_SECURITY, describeThing, memoryStorage } from './testing'
import type { ThingDescription } from './td'
import { TOKEN_KEY, Token, asksForToken, tokenOf, type TokenStorage } from './token'

/** A window's storage events, which a test sends as another tab would. */
function otherTab() {
  const listeners: ((event: StorageEvent) => void)[] = []
  return {
    events: {
      addEventListener: (type: string, listener: (event: StorageEvent) => void) => {
        if (type === 'storage') listeners.push(listener)
      },
    } as Pick<Window, 'addEventListener'>,
    /** Another tab changed the storage at `key`: null as it cleared it. */
    changed(key: string | null = TOKEN_KEY) {
      for (const listener of listeners) listener({ key } as StorageEvent)
    },
  }
}

/** A token kept in a storage of the test's own, which starts with `kept`. */
function keeper(kept: Record<string, string> = {}) {
  const storage = memoryStorage(kept)
  const tab = otherTab()
  const token = new Token({ storage, events: tab.events })
  return { token, storage, tab }
}

/** Whether `promise` has settled, and how, once what is due now has run. */
async function settled(promise: Promise<unknown>): Promise<'pending' | 'resolved' | 'rejected'> {
  let state: 'pending' | 'resolved' | 'rejected' = 'pending'
  promise.then(
    () => (state = 'resolved'),
    () => (state = 'rejected'),
  )
  for (let i = 0; i < 5; i += 1) await Promise.resolve()
  return state
}

const asking = { stage: describeThing('stage', {}, { security: 'token' }) }
const open = { stage: describeThing('stage', {}, { security: 'none' }) }

describe('what asks for the token', () => {
  it('is a description whose security names a bearer scheme', () => {
    expect(asksForToken({ title: 'stage', ...BEARER })).toBe(true)
    expect(asksForToken({ title: 'stage', ...BEARER, security: ['bearer_sc'] })).toBe(true)
    const shouted: ThingDescription = {
      title: 'stage',
      security: 'token',
      securityDefinitions: { token: { scheme: 'Bearer' } },
    }
    expect(asksForToken(shouted)).toBe(true)
  })

  it('isn’t one with no security, or one that names no scheme it defines', () => {
    expect(asksForToken({ title: 'stage', ...NO_SECURITY })).toBe(false)
    expect(asksForToken({ title: 'stage' })).toBe(false)
    expect(asksForToken({ title: 'stage', security: 'bearer_sc' })).toBe(false)
    const elsewhere = { ...BEARER, security: 'other' }
    expect(asksForToken({ title: 'stage', ...elsewhere })).toBe(false)
  })
})

describe('the token kept', () => {
  it('is read from the browser’s storage, its spaces taken off', () => {
    const { token } = keeper({ [TOKEN_KEY]: '  s3cret\n' })
    expect([token.current, token.kept.value]).toEqual(['s3cret', true])
    expect(token.header()).toBe('Bearer s3cret')
    expect(keeper({ [TOKEN_KEY]: ' ' }).token.kept.value).toBe(false)
    expect(keeper().token.current).toBeUndefined()
    expect(keeper().token.header()).toBeUndefined()
  })

  it('is kept as it is given, and forgotten as the browser signs out', () => {
    const { token, storage } = keeper()
    token.give(' s3cret ')
    expect(storage.kept.get(TOKEN_KEY)).toBe('s3cret')
    expect([token.current, token.kept.value]).toEqual(['s3cret', true])
    token.forget()
    expect(storage.kept.has(TOKEN_KEY)).toBe(false)
    expect([token.current, token.kept.value]).toEqual([undefined, false])
    expect(() => token.give('  ')).toThrow()
    expect(tokenOf('\tabc \r\n')).toBe('abc')
  })

  it('lasts the visit where the browser keeps nothing', () => {
    const refusing: TokenStorage = {
      getItem: () => {
        throw new DOMException('refused', 'SecurityError')
      },
      setItem: () => {
        throw new DOMException('full', 'QuotaExceededError')
      },
      removeItem: () => {
        throw new DOMException('refused', 'SecurityError')
      },
    }
    for (const storage of [refusing, null]) {
      const token = new Token({ storage, events: null })
      expect(token.current).toBeUndefined()
      token.give('s3cret')
      expect(token.current).toBe('s3cret')
      token.forget()
      expect(token.current).toBeUndefined()
    }
  })
})

describe('the token wanted', () => {
  it('is what the descriptions say: asked for while none is kept', () => {
    const { token } = keeper()
    expect([token.wanted.value, token.asked.value, token.ready]).toEqual([false, undefined, true])
    token.describe(asking)
    expect([token.wanted.value, token.asked.value, token.ready]).toEqual([true, 'missing', false])
    token.give('s3cret')
    expect([token.asked.value, token.ready]).toEqual([undefined, true])
  })

  it('isn’t asked for when one is kept, nor read from no descriptions', () => {
    const { token } = keeper({ [TOKEN_KEY]: 's3cret' })
    token.describe(asking)
    expect([token.wanted.value, token.asked.value]).toEqual([true, undefined])
    token.describe({})
    expect(token.wanted.value).toBe(true)
  })

  it('lets what waits go on without it once the descriptions ask for none', async () => {
    const { token } = keeper()
    token.describe(asking)
    const waited = token.needed()
    expect(await settled(waited)).toBe('pending')
    token.describe(open)
    expect([token.wanted.value, token.asked.value]).toEqual([false, undefined])
    expect(await settled(waited)).toBe('resolved')
    expect(token.waiting).toBe(0)
  })

  it('gives a socket its first message only while the service asks for one', () => {
    const { token } = keeper({ [TOKEN_KEY]: 's3cret' })
    expect(token.firstMessage()).toBeUndefined()
    token.describe(asking)
    expect(token.firstMessage()).toBe('{"authorization":"Bearer s3cret"}')
    expect(token.firstMessage('other')).toBe('{"authorization":"Bearer other"}')
    token.forget()
    expect(token.firstMessage()).toBeUndefined()
  })
})

describe('a call refused', () => {
  it('without the token asks for it, and waits until it is given', async () => {
    const { token } = keeper()
    const waited = token.refused(undefined)
    expect([token.wanted.value, token.asked.value, token.waiting]).toEqual([true, 'missing', 1])
    expect(await settled(waited)).toBe('pending')
    token.give('s3cret')
    expect(await settled(waited)).toBe('resolved')
    expect([token.asked.value, token.waiting]).toEqual([undefined, 0])
  })

  it('with the token kept forgets it, says it was refused, and waits for the next', async () => {
    const { token, storage } = keeper({ [TOKEN_KEY]: 'old' })
    const waited = token.refused('old')
    expect(storage.kept.has(TOKEN_KEY)).toBe(false)
    expect([token.current, token.kept.value, token.asked.value]).toEqual([
      undefined,
      false,
      'refused',
    ])
    // Another call refused meanwhile says what was said: the token was refused.
    void token.refused(undefined)
    expect(token.asked.value).toBe('refused')
    token.give('new')
    expect(await settled(waited)).toBe('resolved')
  })

  it('with a token since replaced goes again at once, with the new one', async () => {
    const { token } = keeper({ [TOKEN_KEY]: 'new' })
    expect(await settled(token.refused('old'))).toBe('resolved')
    expect([token.current, token.asked.value]).toEqual(['new', undefined])
  })

  it('takes a token another tab kept that this one hasn’t heard of', async () => {
    const { token, storage } = keeper({ [TOKEN_KEY]: 'old' })
    storage.kept.set(TOKEN_KEY, 'new')
    expect(await settled(token.refused('old'))).toBe('resolved')
    expect(token.current).toBe('new')
  })

  it('stops waiting as its caller gives up, with the caller’s reason', async () => {
    const { token } = keeper()
    const controller = new AbortController()
    const waited = token.refused(undefined, controller.signal)
    controller.abort(new Error('left the page'))
    await expect(waited).rejects.toThrow('left the page')
    expect(token.waiting).toBe(0)
    const aborted = AbortSignal.abort(new Error('gone'))
    await expect(token.refused(undefined, aborted)).rejects.toThrow('gone')
    await expect(token.needed(aborted)).rejects.toThrow('gone')
    expect(token.waiting).toBe(0)
  })
})

describe('a socket that needs the token', () => {
  it('may open at once when the service asks for none, or one is kept', async () => {
    expect(await settled(keeper().token.needed())).toBe('resolved')
    const { token } = keeper({ [TOKEN_KEY]: 's3cret' })
    token.describe(asking)
    expect(await settled(token.needed())).toBe('resolved')
  })

  it('waits for the token while the service asks for one and none is kept', async () => {
    const { token } = keeper()
    token.describe(asking)
    const waited = token.needed()
    expect([await settled(waited), token.waiting]).toEqual(['pending', 1])
    token.give('s3cret')
    expect(await settled(waited)).toBe('resolved')
  })
})

describe('signing out', () => {
  it('tells what was opened with the token, and asks for it again', () => {
    const { token } = keeper({ [TOKEN_KEY]: 's3cret' })
    token.describe(asking)
    let told = 0
    const leave = token.onForget(() => (told += 1))
    token.forget()
    expect([told, token.asked.value]).toEqual([1, 'signed-out'])
    // With nothing kept, there is nothing to sign out of.
    token.forget()
    expect(told).toBe(1)
    token.give('again')
    leave()
    token.forget()
    expect(told).toBe(1)
  })

  it('asks for nothing of a service that wants no token', () => {
    const { token } = keeper({ [TOKEN_KEY]: 's3cret' })
    token.describe(open)
    token.forget()
    expect(token.asked.value).toBeUndefined()
  })
})

describe('another tab', () => {
  it('that is given the token lets what waits here go on with it', async () => {
    const { token, storage, tab } = keeper()
    token.describe(asking)
    const waited = token.needed()
    storage.kept.set(TOKEN_KEY, 's3cret')
    tab.changed()
    expect(await settled(waited)).toBe('resolved')
    expect([token.current, token.asked.value]).toEqual(['s3cret', undefined])
  })

  it('that signs out signs this one out too', () => {
    const { token, storage, tab } = keeper({ [TOKEN_KEY]: 's3cret' })
    token.describe(asking)
    let told = 0
    token.onForget(() => (told += 1))
    storage.kept.delete(TOKEN_KEY)
    tab.changed(null)
    expect([token.current, told, token.asked.value]).toEqual([undefined, 1, 'signed-out'])
  })

  it('changes nothing here by what it keeps under other keys, or by the same token', () => {
    const { token, storage, tab } = keeper({ [TOKEN_KEY]: 's3cret' })
    let told = 0
    token.onForget(() => (told += 1))
    storage.kept.delete(TOKEN_KEY)
    tab.changed('tetera.theme')
    expect(token.current).toBe('s3cret')
    storage.kept.set(TOKEN_KEY, 's3cret')
    tab.changed()
    expect([token.current, told]).toEqual(['s3cret', 0])
  })
})
