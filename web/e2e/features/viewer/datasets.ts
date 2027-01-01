// The viewer's datasets for its end-to-end tests (P4.09), seeded by the test kit as the Gallery's
// are (../gallery/seed.ts), each minute after the one before from 10:00 UTC on 22 December 2026:
// a scan of six sites; the stitched image P4.04's `stitch` made of it, its pyramid 3,000 × 2,000
// pixels, four times the viewer's box across, so that it zooms to its pixels and past them; and a
// sequence of seven frames, ten seconds apart, with a preview of each. Each frame's record is one
// the server wrote, taken from a run (records/frame.json, P4.09's notes): the seed puts each
// frame's place in it, by its dataset's kind.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import type { Seeded } from '../gallery/seed.js'

/** The datasets, by name. */
export const SCAN = 'Kidney scan'
export const STITCHED = 'Kidney scan, stitched'
export const SEQUENCE = 'Dividing cells'

/** The stitched image's size, in its pixels. */
export const MOSAIC = { width: 3000, height: 2000 } as const

/** The sequence's frames, and the seconds between each and the next. */
export const FRAMES = 7
export const EVERY = 10

/** A frame's record as the server wrote it, from a capture on the simulated instrument. */
export const FRAME_RECORD = JSON.parse(
  readFileSync(join(import.meta.dirname, 'records', 'frame.json'), 'utf8'),
) as Record<string, unknown>

/** The moment `n` minutes after 10:00 on 22 December 2026, in RFC 3339. */
function at(n: number): string {
  return new Date(Date.UTC(2026, 11, 22, 10, n)).toISOString().replace('.000Z', 'Z')
}

/** The seed, the oldest first. */
export const DATASETS: readonly Seeded[] = [
  {
    at: at(0),
    spec: {
      name: SCAN,
      kind: 'scan',
      planned: 6,
      shape: { format: { kind: 'rgb8' }, width: 160, height: 120 },
    },
    seconds: 30,
    record: FRAME_RECORD,
  },
  {
    at: at(1),
    spec: { name: STITCHED, kind: 'result', workflow: 'stitch' },
    from: 0,
    pyramid: MOSAIC,
    seconds: 4,
  },
  {
    at: at(2),
    spec: {
      name: SEQUENCE,
      kind: 'sequence',
      planned: FRAMES,
      shape: { format: { kind: 'rgb8' }, width: 320, height: 240 },
    },
    seconds: FRAMES * EVERY,
    record: FRAME_RECORD,
    previews: true,
  },
]
