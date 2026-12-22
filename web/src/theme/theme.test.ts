import { createPinia, setActivePinia } from 'pinia'
import { beforeEach, describe, expect, it } from 'vitest'
import page from '../../index.html?raw'
import { until } from '../ui/testing'
import { useLook } from './store'
import { ACCENTS, applyLook, DEFAULT_LOOK, LOOK_KEY, readLook, THEMES } from './theme'

describe('a kept look', () => {
  it('is read back as kept, each part', () => {
    for (const theme of THEMES) {
      for (const accent of ACCENTS) {
        expect(readLook(JSON.stringify({ theme, accent }))).toEqual({ theme, accent })
      }
    }
  })

  it('is the default where a part is missing or not offered, and wholly where unreadable', () => {
    expect(readLook(undefined)).toEqual(DEFAULT_LOOK)
    expect(readLook('{"theme":"dark"}')).toEqual({ theme: 'dark', accent: 'magenta' })
    expect(readLook('{"accent":"fern","theme":"sepia"}')).toEqual({
      theme: 'system',
      accent: 'fern',
    })
    expect(readLook('{"theme":"DARK","accent":"Fern"}')).toEqual(DEFAULT_LOOK)
    for (const wrong of ['', '{', 'null', '"dark"', '[]', '5', '{"theme":1,"accent":true}']) {
      expect(readLook(wrong), wrong).toEqual(DEFAULT_LOOK)
    }
  })

  it('is applied to the root: a named scheme, or none for the computer, and the accent', () => {
    const root = document.createElement('html')
    applyLook(root, { theme: 'dark', accent: 'fern' })
    expect({ ...root.dataset }).toEqual({ theme: 'dark', accent: 'fern' })
    applyLook(root, { theme: 'system', accent: 'magenta' })
    expect({ ...root.dataset }).toEqual({ accent: 'magenta' })
  })
})

describe("index.html's first lines", () => {
  const script = /<script>([\s\S]*?)<\/script>/.exec(page)?.[1] ?? ''

  /** The root as the script leaves it, with `text` kept. */
  function before(text: string | null): Record<string, string | undefined> {
    const root = document.createElement('html')
    const storage = { getItem: (key: string) => (key === LOOK_KEY ? text : null) }
    new Function('document', 'localStorage', script)({ documentElement: root }, storage)
    return { ...root.dataset }
  }

  it('apply the kept look before the app starts, as the store would', () => {
    expect(script).toContain(LOOK_KEY)
    const kept = [
      null,
      'not json',
      'null',
      '{"theme":"sepia","accent":"teal"}',
      ...THEMES.flatMap((theme) => ACCENTS.map((accent) => JSON.stringify({ theme, accent }))),
    ]
    for (const text of kept) {
      const root = document.createElement('html')
      applyLook(root, readLook(text ?? undefined))
      expect(before(text), String(text)).toEqual({ ...root.dataset })
    }
  })
})

describe('the look store', () => {
  beforeEach(() => {
    localStorage.clear()
    delete document.documentElement.dataset.theme
    setActivePinia(createPinia())
  })

  it('starts from what was kept, and keeps and applies what is chosen', async () => {
    localStorage.setItem(LOOK_KEY, '{"theme":"dark","accent":"harbor"}')
    const look = useLook()
    expect([look.theme, look.accent, look.scheme]).toEqual(['dark', 'harbor', 'dark'])
    look.theme = 'light'
    look.accent = 'mantis'
    await until(() => {
      expect(readLook(localStorage.getItem(LOOK_KEY) ?? undefined)).toEqual({
        theme: 'light',
        accent: 'mantis',
      })
      expect({ ...document.documentElement.dataset }).toEqual({ theme: 'light', accent: 'mantis' })
    })
    look.theme = 'system'
    await until(() => expect(document.documentElement.dataset.theme).toBeUndefined())
    expect(look.scheme).toBe(matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light')
  })
})
