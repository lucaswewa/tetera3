// Buttons, icon buttons and icons, notices and cards: what they say, and what a press tells.
import { afterEach, describe, expect, it } from 'vitest'
import { h } from 'vue'
import Button from './Button.vue'
import Card from './Card.vue'
import IconButton from './IconButton.vue'
import Notice from './Notice.vue'
import { ICON_NAMES, ICONS, readSvg } from './icons'
import { mount, settle, type Mounted } from './testing'

const mounted: Mounted[] = []
const show = (...args: Parameters<typeof mount>) => {
  const m = mount(...args)
  mounted.push(m)
  return m
}
afterEach(() => mounted.splice(0).forEach((m) => m.unmount()))

describe('a button', () => {
  it('is a button of its kind, named by its label, and tells a press', () => {
    const b = show(Button, { label: 'Capture', kind: 'primary', icon: 'check' })
    const button = b.find<HTMLButtonElement>('button')
    expect([button.textContent?.trim(), button.type, button.className]).toEqual([
      'Capture',
      'button',
      'button primary',
    ])
    expect(b.find('svg').getAttribute('aria-hidden')).toBe('true')
    button.click()
    expect(b.emitted.click?.length).toBe(1)
  })

  it('disabled, tells nothing', () => {
    const b = show(Button, { label: 'Delete', kind: 'danger', disabled: true })
    b.find('button').click()
    expect(b.emitted.click).toBeUndefined()
  })
})

describe('an icon button', () => {
  it('is named by its label alone, and passes on what a page puts on it', () => {
    const b = mount(IconButton, { icon: 'close', label: 'Close', 'data-control': 'close' })
    mounted.push(b)
    const button = b.find('button')
    expect(button.getAttribute('aria-label')).toBe('Close')
    expect(button.getAttribute('aria-describedby')).toBeNull()
    expect(button.dataset.control).toBe('close')
    button.click()
    expect(b.emitted.click?.length).toBe(1)
  })
})

describe('the icons', () => {
  it('are read from their files, and a file that holds more than paths is refused', () => {
    for (const name of ICON_NAMES) expect(ICONS[name].paths.length, name).toBeGreaterThan(0)
    expect(readSvg('<svg viewBox="0 0 2 2"><path d="M0 0"/></svg>')).toEqual({
      viewBox: '0 0 2 2',
      paths: ['M0 0'],
    })
    expect(() => readSvg('<svg viewBox="0 0 2 2"><circle r="1"/></svg>')).toThrow('only paths')
    expect(() => readSvg('<svg><path d="M0 0"/></svg>')).toThrow('viewBox')
  })
})

describe('a notice', () => {
  it('says its tone, not only shows it, and is live only when asked', async () => {
    const n = show(
      Notice,
      { tone: 'warning', title: 'Near the limit' },
      { default: () => '0.4 mm' },
    )
    expect(n.find('.title').textContent).toBe('Warning: Near the limit')
    expect(n.find('.text').textContent).toBe('0.4 mm')
    expect(n.find('.notice').getAttribute('role')).toBeNull()
    n.props.live = true
    await settle()
    expect(n.find('.notice').getAttribute('role')).toBe('alert')
    n.props.tone = 'success'
    await settle()
    expect(n.find('.notice').getAttribute('role')).toBe('status')
  })

  it('dismissible, has a button that says which, and tells it', () => {
    const n = show(Notice, { title: 'Saved', dismissible: true })
    const button = n.find('button')
    expect(button.getAttribute('aria-label')).toBe('Dismiss: Saved')
    button.click()
    expect(n.emitted.dismiss?.length).toBe(1)
  })
})

describe('a card', () => {
  it('holds its title, what is in it, and its actions at its foot', () => {
    const c = show(
      Card,
      { title: 'Capture 12' },
      { default: () => h('p', '16 bits'), actions: () => h('button', 'Open') },
    )
    expect(c.find('h3').textContent).toBe('Capture 12')
    expect(c.find('.actions button').textContent).toBe('Open')
    const bare = show(Card, {}, { default: () => h('p', 'Alone') })
    expect(bare.root.querySelector('h3, .actions')).toBeNull()
  })
})
