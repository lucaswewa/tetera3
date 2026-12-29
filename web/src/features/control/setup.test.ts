// The camera as it is set now, as the double-click holds the mapping against it: its mode's
// frames cut to its region and binned, whole bins only and a Bayer mosaic kept even, as
// tetera-hal's layout makes them; and its setup as it is configured, its `config`.
import { describe, expect, it } from 'vitest'
import type { Setup } from './mapping'
import { frameSize, setupNow, type Camera, type Configured } from './setup'

const CAMERA: Camera = {
  model: 'Tetera simulated camera',
  serial: null,
  modes: [
    { id: 0, width: 1600, height: 1200 },
    { id: 1, width: 800, height: 600 },
  ],
}

const BAYER = { kind: 'bayer16', pattern: 'RGGB', significant_bits: 12 }
const MONO = { kind: 'mono8' }

const THEN: Setup = {
  camera: 'Tetera simulated camera',
  serial: null,
  mode: 0,
  format: BAYER,
  binning: { x: 1, y: 1 },
  roi: null,
  width: 1600,
  height: 1200,
  objective: null,
}

describe('the camera as it is set now', () => {
  it('makes its frames from its mode, cut to its region and binned, as tetera-hal does', () => {
    const one = { x: 1, y: 1 }
    expect(frameSize(CAMERA, 0, null, one, BAYER)).toEqual({ width: 1600, height: 1200 })
    expect(frameSize(CAMERA, 1, null, one, BAYER)).toEqual({ width: 800, height: 600 })
    const region = { x: 10, y: 20, width: 301, height: 203 }
    expect(frameSize(CAMERA, 0, region, { x: 2, y: 4 }, MONO)).toEqual({ width: 150, height: 50 })
    // Whole bins, then even for a mosaic: 150 and 50 stay; 301 unbinned is 300.
    expect(frameSize(CAMERA, 0, region, one, BAYER)).toEqual({ width: 300, height: 202 })
    expect(frameSize(CAMERA, 2, null, one, BAYER), 'no such mode').toBeUndefined()
    const beyond = { x: 1500, y: 0, width: 200, height: 100 }
    expect(frameSize(CAMERA, 0, beyond, one, BAYER), 'beyond the mode').toBeUndefined()
  })

  it('is as the camera is configured, its frames made from its mode, region and binning', () => {
    const one = { x: 1, y: 1 }
    const configured: Configured = {
      mode: 0,
      format: MONO,
      binning: { x: 2, y: 2 },
      roi: { x: 0, y: 0, width: 800, height: 600 },
    }
    expect(setupNow(CAMERA, configured, '10x')).toEqual({
      ...THEN,
      format: MONO,
      binning: { x: 2, y: 2 },
      roi: { x: 0, y: 0, width: 800, height: 600 },
      width: 400,
      height: 300,
      objective: '10x',
    })
    // Its binned mode, whole: no region is none.
    expect(setupNow(CAMERA, { mode: 1, format: BAYER, binning: one }, null)).toEqual({
      ...THEN,
      mode: 1,
      width: 800,
      height: 600,
    })
    expect(setupNow(CAMERA, { mode: 0, format: BAYER, binning: one, roi: null }, null)).toEqual(
      THEN,
    )
    const named = { ...CAMERA, serial: 'SN-7' }
    expect(setupNow(named, { mode: 0, format: BAYER, binning: one }, null)?.serial).toBe('SN-7')
    expect(setupNow(CAMERA, { mode: 3, format: BAYER, binning: one }, null)).toBeUndefined()
  })
})
