// The Gallery's datasets for its end-to-end tests (P1.27): twenty, the oldest first, each five
// minutes after the one before from 09:00 UTC on 22 December 2026. Fifteen captures; then a
// scan stopped part of the way; a Z-stack of raw Bayer frames, which the viewer draws itself; a
// sequence of 12-bit grey frames; a burst with a preview of each frame; and a result from the
// first capture, a table with no frames. Eighteen show to a page, the newest first, so the two
// oldest captures are on the second.
import type { Seeded } from './seed.js'

/** The slides the captures are of, the oldest first. */
export const SLIDES = [
  'Kidney cortex',
  'Liver lobule',
  'Lung alveoli',
  'Blood smear',
  'Bone marrow',
  'Skin section',
  'Colon crypts',
  'Spleen',
  'Thyroid follicles',
  'Muscle fibres',
  'Spinal cord',
  'Cartilage',
  'Pancreatic islets',
  'Lymph node',
  'Cheek cells',
] as const

/** The datasets that aren't captures, by name, the oldest first. */
export const SCAN = 'Tissue scan'
export const STACK = 'Onion skin stack'
export const SEQUENCE = 'Yeast growth'
export const BURST = 'Mitosis burst'
export const RESULT = 'Cell counts'

const CAMERA = { name: 'camera', model: 'Simulated camera' }
const OBJECTIVE = { name: '20× Plan', magnification: 20, numerical_aperture: 0.4 }

/** The moment `n` five minutes after 09:00 on 22 December 2026, in RFC 3339. */
function at(n: number): string {
  return new Date(Date.UTC(2026, 11, 22, 9, 5 * n)).toISOString().replace('.000Z', 'Z')
}

/** A frame's record at stage position `n`. */
function record(n: number) {
  return {
    camera: CAMERA,
    stage: { x: 1_250 + 410 * n, y: -820 + 95 * n, z: 12.5 },
    objective: OBJECTIVE,
  }
}

/** The seed. */
export const DATASETS: readonly Seeded[] = [
  ...SLIDES.map((name, n): Seeded => ({
    at: at(n),
    spec: {
      name,
      kind: 'capture',
      shape: { format: { kind: 'rgb8' }, width: 320, height: 240 },
    },
    record: record(n),
    exposure_ms: 12 + n,
  })),
  {
    at: at(15),
    spec: {
      name: SCAN,
      kind: 'scan',
      planned: 9,
      shape: { format: { kind: 'mono8' }, width: 256, height: 192 },
    },
    frames: 4,
    seconds: 42,
    record: record(15),
    incomplete: 'the stage stopped',
  },
  {
    at: at(16),
    spec: {
      name: STACK,
      kind: 'stack',
      shape: { format: { kind: 'bayer8', pattern: 'RGGB' }, width: 256, height: 192 },
    },
    frames: 6,
    seconds: 6,
    record: record(16),
    exposure_ms: 25,
  },
  {
    at: at(17),
    spec: {
      name: SEQUENCE,
      kind: 'sequence',
      shape: { format: { kind: 'mono16', significant_bits: 12 }, width: 160, height: 120 },
    },
    frames: 8,
    seconds: 240,
  },
  {
    at: at(18),
    spec: {
      name: BURST,
      kind: 'burst',
      planned: 5,
      shape: { format: { kind: 'rgb8' }, width: 320, height: 240 },
    },
    seconds: 1.5,
    record: record(18),
    exposure_ms: 10,
    previews: true,
  },
  {
    at: at(19),
    spec: { name: RESULT, kind: 'result', workflow: 'count_cells' },
    from: 0,
    seconds: 2,
    artifacts: [
      {
        artifact: { name: 'counts.csv', kind: 'table', media_type: 'text/csv' },
        text: 'cell,area_um2\n1,212.5\n2,198.0\n3,240.25\n',
      },
    ],
  },
]
