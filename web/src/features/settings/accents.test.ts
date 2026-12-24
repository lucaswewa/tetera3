// The accents as Display offers them: P0.03's nine, each once, in microscope's three groups, each by
// its colour's name, the default's saying so.
import { describe, expect, it } from 'vitest'
import { ACCENTS } from '../../theme/theme'
import { ACCENT_GROUPS, isAccent, labelOf } from './accents'

describe('the accents', () => {
  it('are the nine the tokens offer, each once, in three groups', () => {
    const offered = ACCENT_GROUPS.flatMap((group) => group.accents.map((accent) => accent.id))
    expect([...offered].sort()).toEqual([...ACCENTS].sort())
    expect(ACCENT_GROUPS.map((group) => [group.title, group.accents.length])).toEqual([
      ['Magentas', 3],
      ['Greens', 3],
      ['Blues', 3],
    ])
  })

  it('are named by their colours, the default saying so', () => {
    expect(labelOf('magenta')).toBe('Magenta (default)')
    expect(labelOf('fern')).toBe('Fern green')
    expect(labelOf('harbor')).toBe('Harbor blue')
    expect(ACCENT_GROUPS[0]?.accents.map((accent) => accent.label)).toEqual([
      'Magenta (default)',
      'Amaranth purple',
      'Chinese violet',
    ])
  })

  it('know an accent from anything else', () => {
    expect(isAccent('mantis')).toBe(true)
    expect(isAccent('Mantis')).toBe(false)
    expect(isAccent(undefined)).toBe(false)
  })
})
