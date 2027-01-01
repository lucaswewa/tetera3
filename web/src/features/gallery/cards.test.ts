// What the Gallery shows of a dataset (P1.27): its times as the reader's clock shows them, its
// links resolved against the client's root, its downloads paired with theirs, and what a deletion
// kept said by name; and since P4.09, a sequence frame's time from its record, where a card's
// action takes its dataset, by the action's input, and what the action's job said it did.
import { describe, expect, it } from 'vitest'
import { ROOT } from '../../api/testing'
import {
  actionInput,
  downloadsOf,
  elapsedOf,
  fieldText,
  formatTime,
  frameLink,
  keptBecause,
  keptLines,
  kindsOf,
  resolve,
  sinceStart,
  summaryOf,
  viewable,
  type FrameItem,
} from './cards'
import { CARD_TYPES, RUN_INPUT, datasetId, entry } from './testing'

const UTC = { locale: 'en-GB', timeZone: 'UTC' }

describe('a card', () => {
  it('shows a time as the reader’s clock does, and text as it is', () => {
    expect(formatTime('2026-12-22T10:05:00Z', UTC)).toBe('22 Dec 2026, 10:05:00')
    expect(formatTime('2026-12-22T10:05:00Z', { locale: 'en-GB', timeZone: 'Asia/Tokyo' })).toBe(
      '22 Dec 2026, 19:05:00',
    )
    expect(formatTime('not a time')).toBe('not a time')
    const [size, taken] = entry(5).card.fields
    expect(size === undefined ? '' : fieldText(size)).toBe('64 × 48 px')
    expect(taken === undefined ? '' : fieldText(taken, UTC)).toBe('22 Dec 2026, 10:05:00')
  })

  it('resolves its links against the client’s root', () => {
    const root = new URL(ROOT)
    const one = entry(1, {
      downloads: [{ label: 'Everything (ZIP)' }, { label: 'Metadata', secondary: true }],
    })
    expect(resolve('/api/v1/captures/x/zip', root)).toBe('http://tetera.test/api/v1/captures/x/zip')
    expect(downloadsOf(one, root)).toEqual([
      {
        label: 'Everything (ZIP)',
        href: `http://tetera.test/api/v1/captures/${datasetId(1)}/zip`,
        secondary: false,
      },
      {
        label: 'Metadata',
        href: `http://tetera.test/api/v1/captures/${datasetId(1)}/metadata`,
        secondary: true,
      },
    ])
    expect(frameLink('/api/v1/captures/x/frames/{index}/preview', 12)).toBe(
      '/api/v1/captures/x/frames/12/preview',
    )
  })

  it('leaves out a download with no link, and has no viewer when its type has none, or no frame to show', () => {
    const one = entry(1)
    const lacking = { ...one, links: { ...one.links, downloads: [] } }
    expect(downloadsOf(lacking, new URL(ROOT))).toEqual([])
    expect(viewable(one)).toBe(true)
    expect(viewable(entry(2, { viewer: { type: 'none' } }))).toBe(false)
    expect(viewable(entry(3, { frames: 0 }))).toBe(false)
  })

  it('says why a dataset was kept, by its name where the page shows it', () => {
    expect(keptBecause('busy: dataset 1 is being written')).toBe('is being written')
    expect(keptBecause('not_found: gone')).toBe('was kept: gone')
    expect(keptBecause('')).toBe('was kept')
    const shown = [entry(1), entry(2)]
    const kept = {
      deleted: [datasetId(1)],
      kept: [
        { dataset: datasetId(2), reason: 'busy: being written' },
        { dataset: datasetId(9), reason: 'busy: being written' },
      ],
    }
    expect(keptLines(kept, shown)).toEqual([
      'Capture 2 is being written.',
      'A dataset is being written.',
    ])
  })

  it('knows the kinds its types show', () => {
    expect([...kindsOf(CARD_TYPES.slice(0, 2))]).toEqual(['capture', 'burst'])
  })

  it('says when a sequence’s frame was taken, from its record, to the tenth of a second', () => {
    const item = (record: unknown) => ({ frame: { index: 0, meta: {}, record } }) as FrameItem
    expect(elapsedOf(item({ place: { point: { index: 3, elapsed: 30_213 } } }))).toBe(30_213)
    // A burst's frame, or a record without a place: no time.
    expect(elapsedOf(item({ place: { burst: 2, point: null } }))).toBeUndefined()
    expect(elapsedOf(item({}))).toBeUndefined()
    expect(sinceStart(0)).toBe('0:00:00.0')
    expect(sinceStart(30_213)).toBe('0:00:30.2')
    expect(sinceStart(500)).toBe('0:00:00.5')
    expect(sinceStart(59_960)).toBe('0:01:00.0')
    expect(sinceStart(3_723_450)).toBe('1:02:03.5')
    expect(sinceStart(-40)).toBe('0:00:00.0')
  })

  it('gives a workflow’s run its dataset in its settings, and any other action its dataset', () => {
    const id = datasetId(4)
    expect(actionInput(RUN_INPUT, id)).toEqual({ settings: { dataset: id } })
    // An action whose input names a dataset, one that says nothing of it, or none at all.
    const named = { type: 'object', properties: { dataset: { type: 'string' } } } as const
    expect(actionInput(named, id)).toEqual({ dataset: id })
    expect(actionInput({ type: 'object' }, id)).toEqual({ dataset: id })
    expect(actionInput(undefined, id)).toEqual({ dataset: id })
    // Settings of its own beside a dataset of its own: the dataset, where it names it.
    const both = { type: 'object', properties: { dataset: {}, settings: {} } } as const
    expect(actionInput(both, id)).toEqual({ dataset: id })
  })

  it('says what an action’s job did, as a sentence', () => {
    expect(summaryOf({ result: { summary: 'stitched 6 images into 700 × 500 px' } })).toBe(
      'Stitched 6 images into 700 × 500 px.',
    )
    expect(summaryOf({ result: { summary: 'Done!' } })).toBe('Done!')
    for (const said of [
      undefined,
      null,
      'a word',
      {},
      { result: null },
      { result: { summary: ' ' } },
    ]) {
      expect(summaryOf(said)).toBeUndefined()
    }
  })
})
