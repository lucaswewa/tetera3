// A picture's looks (P4.09): brightness, contrast and saturation, each a whole number of per cent
// from 0 to 200; as a CSS filter, and none for the picture as it is.
import { describe, expect, it } from 'vitest'
import { AS_IT_IS, LOOKS, asItIs, filterOf, lookOf } from './looks'

describe('a picture’s looks', () => {
  it('are the picture as it is, unless changed', () => {
    expect(AS_IT_IS).toEqual({ brightness: 100, contrast: 100, saturation: 100 })
    expect(LOOKS.map((look) => look.label)).toEqual(['Brightness', 'Contrast', 'Saturation'])
    expect(asItIs(AS_IT_IS)).toBe(true)
    expect(asItIs({ ...AS_IT_IS, contrast: 101 })).toBe(false)
    // As it is, the picture is drawn with no filter at all.
    expect(filterOf(AS_IT_IS)).toBe('none')
  })

  it('are drawn as a filter on the screen alone, each within 0 to 200 %', () => {
    expect(filterOf({ brightness: 150, contrast: 80, saturation: 0 })).toBe(
      'brightness(150%) contrast(80%) saturate(0%)',
    )
    expect(filterOf({ brightness: 250, contrast: -5, saturation: 99.6 })).toBe(
      'brightness(200%) contrast(0%) saturate(100%)',
    )
    expect(lookOf(Number.NaN)).toBe(100)
    expect(lookOf(12.4)).toBe(12)
  })
})
