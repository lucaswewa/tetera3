// The Settings tab's sections: each in its group, this browser's first; the one the address names,
// or Display; Simulation and Extensions each listed only while the service serves it, and M3's two
// always.
import { describe, expect, it } from 'vitest'
import { FIRST, GROUPS, SECTIONS, groupOf, listed, sectionNamed } from './sections'

/** The sections' titles, as they are listed while the service serves `served`. */
const titles = (served?: ReadonlySet<string>) =>
  listed(served).flatMap((group) => group.sections.map((section) => section.title))

describe('the sections', () => {
  it('are this browser’s, then the microscope’s, each once', () => {
    expect(GROUPS.map((group) => [group.title, group.sections.map((s) => s.title)])).toEqual([
      ['This browser', ['Display', 'Stage control']],
      [
        'The microscope',
        [
          'Stage',
          'Camera',
          'Camera–stage mapping',
          'Calibration',
          'Simulation',
          'Extensions',
          'System',
        ],
      ],
    ])
    expect(new Set(SECTIONS.map((section) => section.id)).size).toBe(SECTIONS.length)
    for (const section of SECTIONS) expect(groupOf(section).sections).toContain(section)
  })

  it('give the one the address names, or Display', () => {
    expect(sectionNamed('camera').title).toBe('Camera')
    expect(sectionNamed('stage-control').title).toBe('Stage control')
    expect(sectionNamed(undefined)).toBe(FIRST)
    expect(sectionNamed('nonsense')).toBe(FIRST)
    expect(sectionNamed(['camera'])).toBe(FIRST)
    expect(FIRST.title).toBe('Display')
  })

  it('list Simulation only while the service serves it', () => {
    expect(titles(undefined)).not.toContain('Simulation')
    expect(titles(new Set(['stage', 'camera']))).not.toContain('Simulation')
    expect(titles(new Set(['simulation']))).toEqual([
      'Display',
      'Stage control',
      'Stage',
      'Camera',
      'Camera–stage mapping',
      'Calibration',
      'Simulation',
      'System',
    ])
  })

  it('list Extensions only while the service serves it', () => {
    expect(titles(undefined)).not.toContain('Extensions')
    expect(titles(new Set(['simulation']))).not.toContain('Extensions')
    expect(titles(new Set(['extensions', 'simulation']))).toEqual([
      'Display',
      'Stage control',
      'Stage',
      'Camera',
      'Camera–stage mapping',
      'Calibration',
      'Simulation',
      'Extensions',
      'System',
    ])
  })

  it('list M3’s two whatever the service serves', () => {
    for (const served of [undefined, new Set<string>()]) {
      expect(titles(served)).toEqual(
        expect.arrayContaining(['Camera–stage mapping', 'Calibration']),
      )
    }
    expect(sectionNamed('camera-stage-mapping').title).toBe('Camera–stage mapping')
    expect(sectionNamed('calibration').title).toBe('Calibration')
  })

  it('say whose their settings are', () => {
    expect(groupOf(sectionNamed('display')).said).toBe('Kept in this browser, for it alone.')
    expect(groupOf(sectionNamed('system')).said).toBe(
      'Kept by the microscope, for everyone who uses it.',
    )
  })
})
