// The calibration wizard's place (P3.09, placed by P3.00): it shows nothing yet, opened or not, so
// that the shell looks as it did; Settings › Calibration says what it will hold.
import { afterEach, describe, expect, it } from 'vitest'
import { mount, settle } from '../../ui/testing'
import { CalibrationSettings, CalibrationWizard, closeWizard, openWizard } from '.'

afterEach(() => {
  closeWizard()
  document.body.innerHTML = ''
})

describe('the calibration wizard’s place', () => {
  it('shows nothing yet, opened or not', async () => {
    const m = mount(CalibrationWizard)
    expect(m.root.textContent).toBe('')
    openWizard()
    await settle()
    expect(m.root.textContent).toBe('')
    m.unmount()
  })

  it('has Settings › Calibration say what it will hold', () => {
    const m = mount(CalibrationSettings)
    expect(m.root.textContent).toContain('Not built yet.')
    m.unmount()
  })
})
