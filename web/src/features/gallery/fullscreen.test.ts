// The viewer filling the screen (P4.09), on a document by hand: entered and left, heard when the
// browser leaves it, left as its scope ends; left when asked before the browser has said it fills
// the screen; a refusal taken quietly; and nothing offered where the browser can't fill the screen.
import { describe, expect, it } from 'vitest'
import { effectScope } from 'vue'
import { until } from '../../ui/testing'
import { useFullScreen } from './fullscreen'

/**
 * A document by hand, whose element fills the screen as the browser's would; one that is `slow`
 * fills it without saying so, as the browser does for a moment.
 */
function screenOf({ enabled = true, refuse = false, slow = false } = {}) {
  const target = new EventTarget()
  const element = document.createElement('div')
  let shown: Element | null = null
  const asked: string[] = []
  const change = (to: Element | null) => {
    shown = to
    if (!slow) target.dispatchEvent(new Event('fullscreenchange'))
  }
  element.requestFullscreen = () => {
    asked.push('enter')
    if (refuse) return Promise.reject(new TypeError('not allowed'))
    change(element)
    return Promise.resolve()
  }
  const page = Object.defineProperties(target, {
    fullscreenEnabled: { value: enabled },
    fullscreenElement: { get: () => shown },
    exitFullscreen: {
      value: () => {
        asked.push('leave')
        change(null)
        return Promise.resolve()
      },
    },
  }) as unknown as Document
  const scope = effectScope()
  const screen = scope.run(() => useFullScreen(() => element, page))
  if (screen === undefined) throw new Error('no scope')
  return { screen, scope, asked, change, element }
}

describe('full screen', () => {
  it('fills the screen with the element, and stops, as asked', async () => {
    const { screen, asked } = screenOf()
    expect(screen.offered).toBe(true)
    expect(screen.full.value).toBe(false)
    await screen.toggle()
    expect(screen.full.value).toBe(true)
    await screen.toggle()
    expect(screen.full.value).toBe(false)
    expect(asked).toEqual(['enter', 'leave'])
    // Left when it doesn't fill the screen: nothing to leave.
    await screen.leave()
    expect(asked).toEqual(['enter', 'leave'])
  })

  it('hears the browser leave it, and leaves as its scope ends', async () => {
    const { screen, scope, asked, change } = screenOf()
    await screen.toggle()
    change(null)
    expect(screen.full.value).toBe(false)
    await screen.toggle()
    scope.stop()
    await until(() => expect(asked).toEqual(['enter', 'enter', 'leave']))
  })

  it('leaves when asked before the browser has said it fills the screen', async () => {
    const { screen, asked } = screenOf({ slow: true })
    await screen.toggle()
    expect(screen.full.value).toBe(false)
    expect(screen.filling()).toBe(true)
    await screen.toggle()
    expect(screen.filling()).toBe(false)
    expect(asked).toEqual(['enter', 'leave'])
  })

  it('takes a refusal quietly, and offers nothing where the browser can’t', async () => {
    const refused = screenOf({ refuse: true })
    await refused.screen.toggle()
    expect(refused.screen.full.value).toBe(false)
    const none = screenOf({ enabled: false })
    expect(none.screen.offered).toBe(false)
    await none.screen.toggle()
    expect(none.asked).toEqual([])
  })
})
