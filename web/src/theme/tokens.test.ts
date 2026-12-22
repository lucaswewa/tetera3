import { describe, expect, it } from 'vitest'
import base from './base.css?raw'
import { contrast, isColour, readRules, resolveColour, rootDeclarations, rootTokens } from './css'
import { LEAST, PAIRS, SURFACES } from './pairs'
import { ACCENTS, SCHEMES } from './theme'
import tokensCss from './tokens.css?raw'

const rules = readRules(tokensCss)

/** The root as the app may have it: no accent named, which is magenta, then each accent. */
const ROOTS = [
  { label: 'no accent named', attributes: {} },
  ...ACCENTS.map((accent) => ({ label: accent, attributes: { 'data-accent': accent } })),
]

describe('every pair the tokens allow', () => {
  for (const scheme of SCHEMES) {
    for (const { label, attributes } of ROOTS) {
      it(`reads in ${scheme}, with ${label}`, () => {
        const tokens = rootTokens(rules, attributes)
        const short = PAIRS.flatMap(({ fore, back, kind }) => {
          const ratio = contrast(
            resolveColour(`var(${fore})`, tokens, scheme),
            resolveColour(`var(${back})`, tokens, scheme),
          )
          return ratio < LEAST[kind]
            ? [
                `${fore} on ${back}: ${ratio.toFixed(2)} in ${scheme} with ${label}, under ${LEAST[kind]}`,
              ]
            : []
        })
        expect(short).toEqual([])
      })
    }
  }

  it("holds text to WCAG's 4.5 to 1 (1.4.3), large or not, and a control's line to 3 (1.4.11)", () => {
    expect(LEAST).toEqual({ text: 4.5, line: 3 })
  })

  it('names only colour tokens, and each pair once', () => {
    const tokens = rootTokens(rules)
    for (const { fore, back } of PAIRS) {
      expect(isColour(fore, tokens), fore).toBe(true)
      expect(isColour(back, tokens), back).toBe(true)
    }
    const named = PAIRS.map(({ fore, back, kind }) => `${fore} ${back} ${kind}`)
    expect(new Set(named).size).toBe(named.length)
  })

  it('has every text role written on something, and something written on every surface', () => {
    const tokens = [...rootTokens(rules).keys()]
    const text = tokens.filter((name) => /^--text|^--accent-text$|^--accent-on-fill$/.test(name))
    const written = new Set(PAIRS.filter((p) => p.kind === 'text').map((p) => p.fore))
    expect(text.filter((name) => !written.has(name))).toEqual([])
    const surfaces = tokens.filter((name) => name.startsWith('--surface-'))
    const under = new Set(PAIRS.filter((p) => p.kind === 'text').map((p) => p.back))
    expect(surfaces.filter((name) => !under.has(name))).toEqual([])
    expect(SURFACES.every((name) => surfaces.includes(name))).toBe(true)
  })
})

describe('the tokens', () => {
  it('work out every colour, in both schemes with each accent', () => {
    for (const { attributes } of ROOTS) {
      const tokens = rootTokens(rules, attributes)
      const colours = [...tokens.keys()].filter((name) => isColour(name, tokens))
      expect(colours.length).toBeGreaterThan(25)
      for (const scheme of SCHEMES) {
        for (const name of colours)
          expect(() => resolveColour(`var(${name})`, tokens, scheme), name).not.toThrow()
      }
    }
  })

  it('style the accents offered, no more and no fewer, magenta the default', () => {
    const styled = rules.flatMap((rule) =>
      rule.selectors.flatMap((s) => /^\[data-accent='([\w-]+)'\]$/.exec(s)?.[1] ?? []),
    )
    expect(styled).toEqual([...ACCENTS])
    // Each its own four, or an accent inside another would take the outer one's.
    for (const rule of rules.filter((r) =>
      r.selectors.some((s) => s.startsWith("[data-accent='")),
    )) {
      expect([...rule.declarations.keys()], rule.selectors.join(', ')).toEqual([
        '--accent-fill',
        '--accent-on-fill',
        '--accent-shade',
        '--accent-text',
      ])
    }
    const fill = (attributes = {}) =>
      resolveColour('var(--accent-fill)', rootTokens(rules, attributes), 'light')
    expect(fill()).toEqual(fill({ 'data-accent': 'magenta' }))
    expect(fill({ 'data-accent': 'no-such' })).toEqual(fill())
  })

  it('make the accent mixes wherever an accent is named, so each takes its own fill', () => {
    const where = rules.filter((rule) => rule.declarations.has('--accent-tint'))
    expect(where.map((rule) => rule.selectors)).toEqual([[':root', '[data-accent]']])
    for (const name of [
      '--accent-fill-hover',
      '--accent-fill-active',
      '--focus-colour',
      '--text-title',
    ]) {
      expect(where[0]?.declarations.has(name), name).toBe(true)
    }
  })

  it("follow the computer's scheme, unless data-theme names one", () => {
    const scheme = (attributes = {}) => rootDeclarations(rules, attributes).get('color-scheme')
    expect(scheme()).toBe('light dark')
    expect(scheme({ 'data-theme': 'light' })).toBe('light')
    expect(scheme({ 'data-theme': 'dark' })).toBe('dark')
  })

  it('make no target under 24 px', () => {
    const controls = [...rootTokens(rules)].filter(([name]) => name.startsWith('--control'))
    expect(controls.length).toBeGreaterThan(1)
    for (const [name, value] of controls) {
      const m = /^([\d.]+)(rem|px)$/.exec(value)
      expect(m, `${name}: ${value}`).not.toBeNull()
      const px = Number(m?.[1]) * (m?.[2] === 'rem' ? 16 : 1)
      expect(px, name).toBeGreaterThanOrEqual(24)
    }
  })

  it('stop all motion for a reader who asks for less', () => {
    const durations = (reduce: boolean) =>
      [...rootTokens(rules, {}, (m) => reduce && m === '(prefers-reduced-motion: reduce)')].filter(
        ([name, value]) => name.startsWith('--motion') && /^\d+m?s$/.test(value),
      )
    expect(durations(false).length).toBe(2)
    expect(durations(false).every(([, value]) => parseFloat(value) > 0)).toBe(true)
    expect(durations(true).map(([, value]) => value)).toEqual(['0ms', '0ms'])
    const stop = readRules(base).find(
      (rule) => rule.media === '(prefers-reduced-motion: reduce)' && rule.selectors.includes('*'),
    )
    expect(stop?.declarations.get('animation-duration')).toBe('0s !important')
    expect(stop?.declarations.get('transition-duration')).toBe('0s !important')
  })
})
