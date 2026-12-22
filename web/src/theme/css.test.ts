import { describe, expect, it } from 'vitest'
import {
  contrast,
  isColour,
  luminance,
  readRules,
  resolveColour,
  rootDeclarations,
  rootSpecificity,
  rootTokens,
  type Colour,
} from './css'

/** A colour's channels in 0–255, rounded to a hundredth, and its alpha. */
const bytes = (c: Colour) => [c.r, c.g, c.b].map((v) => Math.round(v * 25500) / 100).concat(c.alpha)

const tokens = (entries: Record<string, string>) => new Map(Object.entries(entries))
const light = (value: string, map = tokens({})) => bytes(resolveColour(value, map, 'light'))

describe("the stylesheet's reader", () => {
  it('reads rules, their selectors and declarations, and what is under @media', () => {
    const rules = readRules(`
      /* a comment { with a brace } */
      :root, [data-accent='fern'] { --a: #fff;  --b:  light-dark( #000 ,  #fff ) ; COLOR-SCHEME: light }
      :where(h1, h2) { margin: 0 }
      @media (prefers-reduced-motion: reduce) { :root { --motion: 0ms } }
    `)
    expect(rules).toEqual([
      {
        selectors: [':root', "[data-accent='fern']"],
        declarations: tokens({
          '--a': '#fff',
          '--b': 'light-dark( #000 , #fff )',
          'color-scheme': 'light',
        }),
        media: undefined,
      },
      { selectors: [':where(h1, h2)'], declarations: tokens({ margin: '0' }), media: undefined },
      {
        selectors: [':root'],
        declarations: tokens({ '--motion': '0ms' }),
        media: '(prefers-reduced-motion: reduce)',
      },
    ])
  })

  it('refuses what it would only guess at', () => {
    expect(() => readRules(':root { --a: 1 } stray')).toThrow('`stray` is outside any rule')
    expect(() => readRules(':root { --a: 1')).toThrow('never closed')
    expect(() => readRules('@supports (color: red) { :root { --a: 1 } }')).toThrow("isn't read")
    expect(() => readRules(':root { nonsense }')).toThrow("isn't a declaration")
  })

  it('knows which selectors reach the root, and how specifically', () => {
    const fern = { 'data-accent': 'fern' }
    expect(rootSpecificity(':root', {})).toBe(10)
    expect(rootSpecificity('html', {})).toBe(1)
    expect(rootSpecificity("[data-accent='fern']", fern)).toBe(10)
    expect(rootSpecificity('[data-accent="fern"]', fern)).toBe(10)
    expect(rootSpecificity('[data-accent]', fern)).toBe(10)
    expect(rootSpecificity("[data-accent='mantis']", fern)).toBe(-1)
    expect(rootSpecificity('[data-accent]', {})).toBe(-1)
    expect(rootSpecificity(":root[data-theme='dark']", { 'data-theme': 'dark' })).toBe(20)
    expect(rootSpecificity(":root[data-theme='dark']", {})).toBe(-1)
    for (const other of ['body', '.root', '*', ':root .a', ':root:hover']) {
      expect(rootSpecificity(other, {}), other).toBe(-1)
    }
  })

  it('takes the most specific rule, then the later, and @media only when it holds', () => {
    const rules = readRules(`
      :root[data-theme='dark'] { color-scheme: dark }
      :root { color-scheme: light dark; --a: 1; --b: 1 }
      [data-accent='fern'] { --a: 2 }
      [data-accent] { --b: 3 }
      @media (x) { :root { --a: 4 } }
    `)
    const dark = { 'data-theme': 'dark', 'data-accent': 'fern' }
    expect(rootDeclarations(rules, dark).get('color-scheme')).toBe('dark')
    expect(rootDeclarations(rules, {}).get('color-scheme')).toBe('light dark')
    expect(rootTokens(rules, dark)).toEqual(tokens({ '--a': '2', '--b': '3' }))
    expect(rootTokens(rules, {})).toEqual(tokens({ '--a': '1', '--b': '1' }))
    expect(rootTokens(rules, {}, (m) => m === '(x)').get('--a')).toBe('4')
  })

  it('reads hex colours, rgb() and transparent', () => {
    expect(light('#ce2283')).toEqual([206, 34, 131, 1])
    expect(light('#FFF')).toEqual([255, 255, 255, 1])
    expect(light('#0008')).toEqual([0, 0, 0, 0x88 / 255])
    expect(light('#00000080')).toEqual([0, 0, 0, 0x80 / 255])
    expect(light('rgb(206 34 131)')).toEqual([206, 34, 131, 1])
    expect(light('rgb(0 0 0 / 0.4)')).toEqual([0, 0, 0, 0.4])
    expect(light('rgb(100% 0% 50% / 50%)')).toEqual([255, 0, 127.5, 0.5])
    expect(light('rgba(1, 2, 3, 0.5)')).toEqual([1, 2, 3, 0.5])
    expect(light('transparent')).toEqual([0, 0, 0, 0])
    for (const wrong of ['red', '#12', '#12345', 'rgb(1 2)', 'rgb(1 2 3 4 5)', 'rgb(1, x, 3)']) {
      expect(() => light(wrong), wrong).toThrow()
    }
  })

  it('follows var() through its chain, to its fallback, and refuses a loop', () => {
    const map = tokens({
      '--a': 'var(--b)',
      '--b': 'var(--c)',
      '--c': '#102030',
      '--loop': 'var(--loop)',
    })
    expect(light('var(--a)', map)).toEqual([16, 32, 48, 1])
    expect(light('var(--missing, #fff)', map)).toEqual([255, 255, 255, 1])
    expect(() => light('var(--missing)', map)).toThrow("`--missing` isn't defined")
    expect(() => light('var(--loop)', map)).toThrow('refers to itself')
  })

  it('takes light-dark() by the scheme, nested too', () => {
    const map = tokens({
      '--text': 'light-dark(#111111, #eeeeee)',
      '--title': 'light-dark(#aa0000, var(--text))',
    })
    expect(bytes(resolveColour('var(--title)', map, 'light'))).toEqual([170, 0, 0, 1])
    expect(bytes(resolveColour('var(--title)', map, 'dark'))).toEqual([238, 238, 238, 1])
    expect(() => light('light-dark(#fff)')).toThrow('two colours')
  })

  it('mixes color-mix(in srgb) by its weights, as CSS Color 5 says', () => {
    // Magenta held down, against OScope's measured #95185f.
    expect(light('color-mix(in srgb, #ce2283 72.5%, #000000)')).toEqual([149.35, 24.65, 94.97, 1])
    // A weight on one side only: the other is the rest.
    expect(light('color-mix(in srgb, #ff0000 25%, #0000ff)')).toEqual([63.75, 0, 191.25, 1])
    expect(light('color-mix(in srgb, #ff0000, #0000ff 25%)')).toEqual([191.25, 0, 63.75, 1])
    // None: half and half. The weight may come first.
    expect(light('color-mix(in srgb, #ff0000, #0000ff)')).toEqual([127.5, 0, 127.5, 1])
    expect(light('color-mix(in srgb, 25% #ff0000, #0000ff)')).toEqual([63.75, 0, 191.25, 1])
    // Over 100: scaled to it. Under: scaled, and the alpha with them.
    expect(light('color-mix(in srgb, #ff0000 60%, #0000ff 60%)')).toEqual([127.5, 0, 127.5, 1])
    expect(light('color-mix(in srgb, #ff0000 20%, #0000ff 20%)')).toEqual([127.5, 0, 127.5, 0.4])
    // Premultiplied: a transparent colour gives no colour of its own.
    expect(light('color-mix(in srgb, #ff0000, transparent)')).toEqual([255, 0, 0, 0.5])
    expect(() => light('color-mix(in srgb, #fff 0%, #000 0%)')).toThrow('weighs nothing')
    expect(() => light('color-mix(in oklch, #fff, #000)')).toThrow('only in srgb')
    expect(() => light('color-mix(in srgb, #fff 120%, #000)')).toThrow('outside 0% to 100%')
    expect(() => light('color-mix(in srgb, #fff 10% 20%, #000)')).toThrow('one weight')
    expect(() => light('hsl(0 0% 0%)')).toThrow("`hsl()` isn't read")
    expect(() => light('#fff #000')).toThrow("isn't one colour")
    expect(() => light('light-dark(#fff, #000')).toThrow('leaves a function open')
  })

  it('tells a colour token from another', () => {
    const map = tokens({
      '--hex': '#fff',
      '--clear': 'transparent',
      '--mixed': 'color-mix(in srgb, #fff, #000)',
      '--through': 'var(--hex)',
      '--size': '2.5rem',
      '--shadow': '0 1px 2px var(--hex)',
      '--font': "system-ui, 'Segoe UI', sans-serif",
      '--shadows': 'var(--shadow), var(--shadow)',
    })
    expect([...map.keys()].filter((name) => isColour(name, map))).toEqual([
      '--hex',
      '--clear',
      '--mixed',
      '--through',
    ])
    expect(isColour('--missing', map)).toBe(false)
  })
})

describe("WCAG 2.2's contrast", () => {
  const colour = (hex: string) => resolveColour(hex, tokens({}), 'light')

  it('weighs the channels, each made linear by the sRGB curve', () => {
    expect(luminance(colour('#ff0000'))).toBeCloseTo(0.2126, 4)
    expect(luminance(colour('#00ff00'))).toBeCloseTo(0.7152, 4)
    expect(luminance(colour('#0000ff'))).toBeCloseTo(0.0722, 4)
    expect(luminance(colour('#808080'))).toBeCloseTo(0.21586, 5)
    // Below the curve's knee, a straight line.
    expect(luminance(colour('#0a0a0a'))).toBeCloseTo(10 / 255 / 12.92, 6)
  })

  it("gives WCAG's own figures, either way round", () => {
    expect(contrast(colour('#000000'), colour('#ffffff'))).toBeCloseTo(21, 6)
    expect(contrast(colour('#ffffff'), colour('#000000'))).toBeCloseTo(21, 6)
    expect(contrast(colour('#767676'), colour('#ffffff'))).toBeCloseTo(4.54, 2)
    expect(contrast(colour('#777777'), colour('#ffffff'))).toBeCloseTo(4.48, 2)
    expect(contrast(colour('#123456'), colour('#123456'))).toBe(1)
  })

  it('refuses a colour with alpha, which has no contrast of its own', () => {
    expect(() => contrast(colour('#00000080'), colour('#ffffff'))).toThrow('alpha')
    expect(() => contrast(colour('#ffffff'), colour('transparent'))).toThrow('alpha')
  })
})
