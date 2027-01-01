// The calibration wizard's model (P3.09, placed by P3.00): asked to open with every task or some,
// always in its order, and by whom; closed; kept from opening by itself while this browser says
// `off`; the tasks put off, kept until the service starts again; and what a step says it did, in
// sentences (P4.12).
import { afterEach, describe, expect, it } from 'vitest'
import {
  OFF,
  OPENS_BY_ITSELF,
  PUT_OFF,
  TASKS,
  closeWizard,
  openWizard,
  opensByItself,
  putOff,
  putOffNow,
  readPutOff,
  sentences,
  useAsked,
  useOpener,
} from './wizard'

afterEach(() => {
  closeWizard()
  localStorage.clear()
})

describe('the calibration wizard', () => {
  it('is closed until it is asked to open', () => {
    expect(useAsked().value).toBeUndefined()
  })

  it('opens with every task, or with those named, in its order, asked by another tab unless told', () => {
    openWizard()
    expect(useAsked().value).toEqual({ tasks: TASKS })
    expect(useOpener().value).toBe('tab')
    openWizard(['mapping', 'z-direction'])
    expect(useAsked().value?.tasks).toEqual(['z-direction', 'mapping'])
    openWizard(TASKS, 'settings')
    expect(useOpener().value).toBe('settings')
    closeWizard()
    expect(useAsked().value).toBeUndefined()
  })

  it('keeps what it is asked in the shape M3’s kickoff gave it, whoever asks', () => {
    // P3.10's tests read it whole, as JSON: who asked isn't in it.
    openWizard(['mapping'])
    expect(JSON.parse(JSON.stringify(useAsked().value))).toEqual({ tasks: ['mapping'] })
    openWizard(TASKS, 'itself')
    expect(JSON.parse(JSON.stringify(useAsked().value))).toEqual({ tasks: TASKS })
  })

  it('opens by itself unless this browser says it is off', () => {
    expect(opensByItself(localStorage)).toBe(true)
    localStorage.setItem(OPENS_BY_ITSELF, OFF)
    expect(opensByItself(localStorage)).toBe(false)
    localStorage.setItem(OPENS_BY_ITSELF, 'on')
    expect(opensByItself(localStorage)).toBe(true)
  })
})

describe('what is put off', () => {
  const START = '2026-12-29T08:00:00Z'
  const NEXT = '2026-12-29T18:00:00Z'

  it('is kept for the service’s start it was put off in, in the tasks’ order', () => {
    expect(putOffNow(localStorage, START)).toEqual([])
    putOff(localStorage, START, ['mapping'])
    putOff(localStorage, START, ['z-direction', 'mapping'])
    expect(putOffNow(localStorage, START)).toEqual(['z-direction', 'mapping'])
    expect(JSON.parse(localStorage.getItem(PUT_OFF)!)).toEqual({
      started: START,
      tasks: ['z-direction', 'mapping'],
    })
  })

  it('is forgotten once the service has started again', () => {
    putOff(localStorage, START, ['camera'])
    expect(putOffNow(localStorage, NEXT)).toEqual([])
    putOff(localStorage, NEXT, ['range'])
    expect(putOffNow(localStorage, NEXT)).toEqual(['range'])
    expect(putOffNow(localStorage, START)).toEqual([])
  })

  it('is nothing where this browser keeps nothing that reads as it', () => {
    for (const kept of ['{', '"camera"', '{"started": 1, "tasks": []}', '{"started": "x"}']) {
      localStorage.setItem(PUT_OFF, kept)
      expect(readPutOff(localStorage)).toBeUndefined()
    }
    localStorage.setItem(PUT_OFF, JSON.stringify({ started: START, tasks: ['camera', 'focus'] }))
    expect(putOffNow(localStorage, START)).toEqual(['camera'])
  })
})

describe('what a step says it did', () => {
  it('is its texts as sentences, one after another, each ended with a full stop once', () => {
    // Workflows' summaries end without one, as the range's and the camera's do.
    expect(sentences(['x from -600.0 µm to 599.0 µm', 'The zero is set at the middle.'])).toBe(
      'x from -600.0 µm to 599.0 µm. The zero is set at the middle.',
    )
    expect(sentences(['Ran the flat field ', undefined, 'Took 1 master dark'])).toBe(
      'Ran the flat field. Took 1 master dark.',
    )
    expect(sentences(['Done?', 'Done!', 'And so on…'])).toBe('Done? Done! And so on…')
    expect(sentences(['z went up'])).toBe('z went up.')
  })

  it('is nothing where nothing is said', () => {
    expect(sentences([])).toBeUndefined()
    expect(sentences([undefined, ' '])).toBeUndefined()
  })
})
