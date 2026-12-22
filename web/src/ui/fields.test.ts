// Fields with units and number steppers: what is committed, what is refused and said, and what a
// field gives the control in it.
import { afterEach, describe, expect, it } from 'vitest'
import { h } from 'vue'
import Field from './Field.vue'
import NumberField from './NumberField.vue'
import { readNumber, stepNumber } from './number'
import { mount, press, settle, until, type Mounted } from './testing'

const mounted: Mounted[] = []
afterEach(() => mounted.splice(0).forEach((m) => m.unmount()))

function number(props: Record<string, unknown>) {
  const m = mount(NumberField, { label: 'Exposure', ...props })
  mounted.push(m)
  const input = m.find<HTMLInputElement>('input')
  const type = (text: string, key = 'Enter') => {
    input.value = text
    input.dispatchEvent(new Event('input'))
    press(input, key)
  }
  return { m, input, type }
}

describe('a number', () => {
  it('is read with a point, whole when asked, and refused out of range, never moved in', () => {
    expect(readNumber(' 2.5 ')).toEqual({ ok: true, value: 2.5 })
    expect(readNumber('2,5')).toEqual({ ok: false, refusal: { reason: 'comma' } })
    expect(readNumber('2.5', { whole: true })).toEqual({
      ok: false,
      refusal: { reason: 'not-whole' },
    })
    expect(readNumber('0', { min: 1 })).toEqual({ ok: false, refusal: { reason: 'below', min: 1 } })
    expect(readNumber('x')).toEqual({ ok: false, refusal: { reason: 'not-a-number' } })
    expect(stepNumber(0.1, 2, 0.1)).toBe(0.3)
    expect(stepNumber(9, 3, 1, { max: 10 })).toBe(10)
  })
})

describe('a field with a unit', () => {
  it('commits on Enter, and says its value with its unit', async () => {
    const { m, input, type } = number({ modelValue: 20, unit: 'ms' })
    expect(input.getAttribute('aria-valuetext')).toBe('20 ms')
    expect(m.find('.unit').textContent).toBe('ms')
    type('35.5')
    await until(() => {
      expect(m.emitted['update:modelValue']).toEqual([[35.5]])
      expect(input.getAttribute('aria-valuetext')).toBe('35.5 ms')
    })
  })

  it('refuses what is out of range, says why aloud, and Escape takes it back', async () => {
    const { m, input, type } = number({ modelValue: 20, max: 1000 })
    type('2000')
    await until(() => {
      expect(m.emitted.refused).toEqual([[{ reason: 'above', max: 1000 }]])
      expect(input.getAttribute('aria-invalid')).toBe('true')
    })
    expect(m.emitted['update:modelValue']).toBeUndefined()
    const said = m.find(`#${input.getAttribute('aria-describedby')}`)
    expect([said.textContent, said.getAttribute('aria-live')]).toEqual(['At most 1000', 'polite'])
    press(input, 'Escape')
    await until(() =>
      expect([input.value, input.getAttribute('aria-invalid')]).toEqual(['20', null]),
    )
  })

  it('steps by the arrows, stopping at its ends; read only, it changes not', async () => {
    const { m, input } = number({ modelValue: 9, max: 10, step: 1 })
    press(input, 'ArrowUp')
    await until(() => expect(m.props.modelValue).toBe(10))
    press(input, 'ArrowUp')
    await settle()
    expect(m.props.modelValue).toBe(10)
    m.props.readonly = true
    await until(() => expect(input.readOnly).toBe(true))
    press(input, 'ArrowDown')
    await settle()
    expect(m.props.modelValue).toBe(10)
  })
})

describe('a number stepper', () => {
  it('has a button each way, out of the tab order, the one at its end disabled', async () => {
    const { m } = number({ modelValue: 2, min: 1, step: 1, stepper: true, unit: 'µm' })
    const [down, up] = [...m.root.querySelectorAll('button')]
    expect([down?.getAttribute('aria-label'), up?.getAttribute('aria-label')]).toEqual([
      'Step down',
      'Step up',
    ])
    expect(down?.tabIndex).toBe(-1)
    down?.click()
    await until(() => expect([m.props.modelValue, down?.disabled]).toEqual([1, true]))
    up?.click()
    await until(() => expect(m.props.modelValue).toBe(2))
  })
})

describe('a field', () => {
  it('labels the control in it, and describes it by its hint and error', () => {
    const f = mount(
      Field,
      { label: 'Exposure', hint: 'In ms', error: 'Too long' },
      { default: () => h(NumberField, { modelValue: 1, label: 'Ignored in a field' }) },
    )
    mounted.push(f)
    const input = f.find('input')
    expect(f.find('label').getAttribute('for')).toBe(input.id)
    expect(input.getAttribute('aria-label')).toBeNull()
    expect(input.getAttribute('aria-describedby')).toBe(
      `${f.find('.hint').id} ${f.find('.error').id}`,
    )
    expect(input.getAttribute('aria-invalid')).toBe('true')
  })
})
