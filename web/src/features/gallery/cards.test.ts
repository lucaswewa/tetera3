// What the Gallery shows of a dataset (P1.27): its times as the reader's clock shows them, its
// links resolved against the client's root, its downloads paired with theirs, and what a deletion
// kept said by name.
import { describe, expect, it } from 'vitest'
import { ROOT } from '../../api/testing'
import {
  downloadsOf,
  fieldText,
  formatTime,
  frameLink,
  keptBecause,
  keptLines,
  kindsOf,
  resolve,
  viewable,
} from './cards'
import { CARD_TYPES, datasetId, entry } from './testing'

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
})
