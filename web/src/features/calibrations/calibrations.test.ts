// Settings' calibrations (P3.12, placed by P3.00): the two parts mounted in P1.28's sections show
// nothing yet, so that those sections look as they did; the new section says what it will hold.
import { afterEach, describe, expect, it } from 'vitest'
import { mount } from '../../ui/testing'
import { CameraCalibration, MappingSettings, StageMeasurements } from '.'

afterEach(() => {
  document.body.innerHTML = ''
})

describe('Settings’ calibrations', () => {
  it('show nothing in the camera’s and the stage’s sections yet', () => {
    for (const part of [CameraCalibration, StageMeasurements]) {
      const m = mount(part)
      expect(m.root.textContent).toBe('')
      m.unmount()
    }
  })

  it('say what the mapping’s section will hold', () => {
    const m = mount(MappingSettings)
    expect(m.root.textContent).toContain('Not built yet.')
    m.unmount()
  })
})
