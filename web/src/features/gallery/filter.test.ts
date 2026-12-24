// The Gallery's filter (P1.27): a choice for each title the card types have, in the service's
// order, which shows or hides every card type of its title.
import { describe, expect, it } from 'vitest'
import type { CardType } from './cards'
import { choicesOf } from './filter'
import { CARD_TYPES } from './testing'

/** A workflow's own card type for its datasets of `kind`, titled as the kind's standard one. */
function workflowType(kind: 'capture' | 'burst', title: string): CardType {
  const standard = CARD_TYPES.find((type) => type.name === kind)
  if (standard === undefined) throw new Error(`no standard card type ${kind}`)
  return { ...standard, name: `tetera.${kind}`, title, icon: 'other', workflow: 'capture' }
}

const CAPTURES = workflowType('capture', 'Capture')
const BURSTS = workflowType('burst', 'Burst')

describe('the filter', () => {
  it('offers each standard card type, in the service’s order, all shown', () => {
    const choices = choicesOf(CARD_TYPES, [])
    expect(choices.map((choice) => choice.title)).toEqual(CARD_TYPES.map((type) => type.title))
    expect(choices.map((choice) => choice.names)).toEqual(CARD_TYPES.map((type) => [type.name]))
    expect(choices.every((choice) => choice.shown)).toBe(true)
  })

  it('offers a title once, with every card type of it, and the first one’s symbol', () => {
    const choices = choicesOf([...CARD_TYPES, BURSTS, CAPTURES], [])
    expect(choices.map((choice) => choice.title)).toEqual(CARD_TYPES.map((type) => type.title))
    expect(choices[0]).toEqual({
      title: 'Capture',
      icon: 'photo_camera',
      names: ['capture', 'tetera.capture'],
      shown: true,
    })
    expect(choices[1]?.names).toEqual(['burst', 'tetera.burst'])
    // A title of its own is a choice of its own.
    const counts = { ...CAPTURES, name: 'org.example.counts', title: 'Cell counts' }
    const titles = choicesOf([...CARD_TYPES, counts], []).map((choice) => choice.title)
    expect(titles).toEqual([...CARD_TYPES.map((type) => type.title), 'Cell counts'])
  })

  it('hides a title whole if one of its card types is hidden', () => {
    const types = [...CARD_TYPES, BURSTS, CAPTURES]
    const shown = (hidden: readonly string[]) =>
      choicesOf(types, hidden)
        .filter((choice) => choice.shown)
        .map((choice) => choice.title)
    expect(shown(['capture', 'tetera.capture'])).toEqual([
      'Burst',
      'Z-stack',
      'Scan',
      'Sequence',
      'Result',
    ])
    // Hidden before the workflow's own type was registered, the title stays hidden.
    expect(shown(['capture'])).not.toContain('Capture')
    expect(shown(['tetera.burst'])).not.toContain('Burst')
    // A name that isn't a card type's hides nothing.
    expect(shown(['gone'])).toEqual(CARD_TYPES.map((type) => type.title))
  })
})
