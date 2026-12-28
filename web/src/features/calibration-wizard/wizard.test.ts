// The calibration wizard's model (P3.09, placed by P3.00): asked to open with every task or some,
// always in its order; closed; and kept from opening by itself while this browser says `off`.
import { afterEach, describe, expect, it } from 'vitest'
import {
  OFF,
  OPENS_BY_ITSELF,
  TASKS,
  closeWizard,
  openWizard,
  opensByItself,
  useAsked,
} from './wizard'

afterEach(() => {
  closeWizard()
  localStorage.clear()
})

describe('the calibration wizard', () => {
  it('is closed until it is asked to open', () => {
    expect(useAsked().value).toBeUndefined()
  })

  it('opens with every task, or with those named, in its order', () => {
    openWizard()
    expect(useAsked().value?.tasks).toEqual(TASKS)
    openWizard(['mapping', 'z-direction'])
    expect(useAsked().value?.tasks).toEqual(['z-direction', 'mapping'])
    closeWizard()
    expect(useAsked().value).toBeUndefined()
  })

  it('opens by itself unless this browser says it is off', () => {
    expect(opensByItself(localStorage)).toBe(true)
    localStorage.setItem(OPENS_BY_ITSELF, OFF)
    expect(opensByItself(localStorage)).toBe(false)
    localStorage.setItem(OPENS_BY_ITSELF, 'on')
    expect(opensByItself(localStorage)).toBe(true)
  })
})
