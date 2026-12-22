// Selects, switches, sliders, tabs and the accordion: what each shows, what the keyboard and a
// press change, and what a read-only one refuses.
import { afterEach, describe, expect, it } from 'vitest'
import { h } from 'vue'
import Accordion from './Accordion.vue'
import AccordionSection from './AccordionSection.vue'
import Select from './Select.vue'
import Slider from './Slider.vue'
import Switch from './Switch.vue'
import Tabs from './Tabs.vue'
import { mount, press, settle, type Mounted } from './testing'

const mounted: Mounted[] = []
const show = (...args: Parameters<typeof mount>) => {
  const m = mount(...args)
  mounted.push(m)
  return m
}
afterEach(() => mounted.splice(0).forEach((m) => m.unmount()))

const OPTIONS = [
  { value: '4', label: '4×' },
  { value: '10', label: '10×' },
  { value: '40', label: '40×', disabled: true },
]
const listbox = () => document.querySelector('[role="listbox"]')

describe('a select', () => {
  it("shows the chosen option's label, or its placeholder", async () => {
    const s = show(Select, { label: 'Objective', options: OPTIONS, modelValue: '4' })
    const field = s.find('[role="combobox"]')
    expect(field.textContent?.trim()).toBe('4×')
    s.props.modelValue = ''
    s.props.placeholder = 'Choose one'
    await settle()
    expect(field.querySelector('.placeholder')?.textContent?.trim()).toBe('Choose one')
  })

  it('opens on Enter with its options; read only, it is reached and does not open', async () => {
    const s = show(Select, { label: 'Objective', options: OPTIONS, modelValue: '4' })
    press(s.find('[role="combobox"]'), 'Enter')
    await settle()
    expect(listbox()?.querySelectorAll('[role="option"]').length).toBe(3)
    s.unmount()
    mounted.pop()
    await settle()
    expect(listbox()).toBeNull()
    const fixed = show(Select, { label: 'Objective', options: OPTIONS, readonly: true })
    const field = fixed.find<HTMLButtonElement>('[role="combobox"]')
    expect([field.getAttribute('aria-readonly'), field.disabled]).toEqual(['true', false])
    for (const key of ['Enter', ' ', 'ArrowDown']) {
      press(field, key)
      await settle()
      expect(listbox(), key).toBeNull()
    }
  })
})

describe('a switch', () => {
  it('turns on a press; read only or disabled, it stays', async () => {
    const s = show(Switch, { label: 'Stream', modelValue: false })
    const button = s.find('[role="switch"]')
    button.click()
    await settle()
    expect([s.props.modelValue, button.getAttribute('aria-checked')]).toEqual([true, 'true'])
    s.props.readonly = true
    await settle()
    button.click()
    await settle()
    expect(s.props.modelValue).toBe(true)
    expect(button.getAttribute('aria-readonly')).toBe('true')
  })
})

describe('a slider', () => {
  it('moves its value, says it as asked; read only, it is put back', async () => {
    const s = show(Slider, { label: 'Gain', modelValue: 4, max: 10, text: '4 dB' })
    const input = s.find<HTMLInputElement>('input')
    expect(input.getAttribute('aria-valuetext')).toBe('4 dB')
    input.value = '7'
    input.dispatchEvent(new Event('input'))
    await settle()
    expect(s.props.modelValue).toBe(7)
    s.props.readonly = true
    await settle()
    input.value = '2'
    input.dispatchEvent(new Event('input'))
    await settle()
    expect([s.props.modelValue, input.value]).toEqual([7, '7'])
  })
})

describe('tabs', () => {
  const TABS = [
    { value: 'camera', label: 'Camera' },
    { value: 'stage', label: 'Stage' },
    { value: 'wizard', label: 'Wizard', disabled: true },
  ]

  it('show the chosen panel, named by its tab, and a press chooses another', async () => {
    const t = show(
      Tabs,
      { tabs: TABS, label: 'Settings', modelValue: 'camera' },
      { camera: () => h('p', 'Exposure'), stage: () => h('p', 'Steps') },
    )
    expect(t.find('[role="tablist"]').getAttribute('aria-label')).toBe('Settings')
    const tabs = [...t.root.querySelectorAll<HTMLElement>('[role="tab"]')]
    expect(tabs.map((tab) => tab.getAttribute('aria-selected'))).toEqual(['true', 'false', 'false'])
    const panel = t.find('[role="tabpanel"]')
    expect(panel.getAttribute('aria-labelledby')).toBe(tabs[0]?.id)
    expect(panel.textContent).toBe('Exposure')
    // The arrows between tabs are the gallery's end-to-end spec's: happy-dom moves no focus.
    tabs[1]?.dispatchEvent(new MouseEvent('mousedown', { button: 0, bubbles: true }))
    await settle()
    expect(t.props.modelValue).toBe('stage')
    expect(tabs[2]?.hasAttribute('disabled')).toBe(true)
  })
})

describe('an accordion', () => {
  it('opens a section on its title, and closes it again; a disabled one stays shut', async () => {
    const a = show(
      Accordion,
      { modelValue: [] },
      {
        default: () => [
          h(AccordionSection, { value: 'camera', title: 'Camera' }, () => h('p', 'Exposure')),
          h(AccordionSection, { value: 'light', title: 'Light', disabled: true }, () => 'None'),
        ],
      },
    )
    const [camera, light] = [...a.root.querySelectorAll<HTMLButtonElement>('h3 > button')]
    expect(camera?.getAttribute('aria-expanded')).toBe('false')
    camera?.click()
    await settle()
    expect(a.props.modelValue).toEqual(['camera'])
    const region = a.find('[role="region"]')
    expect(region.getAttribute('aria-labelledby')).toBe(camera?.id)
    expect(camera?.getAttribute('aria-controls')).toBe(region.id)
    light?.click()
    await settle()
    expect(a.props.modelValue).toEqual(['camera'])
    camera?.click()
    await settle()
    expect(a.props.modelValue).toEqual([])
  })
})
