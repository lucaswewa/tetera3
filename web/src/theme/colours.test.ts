// A colour is written only in tokens.css (ADR-0007): anywhere else in `src/`, a test fails.
import { describe, expect, it } from 'vitest'

/** CSS Color 4's named colours, `transparent`, and its system colours. */
const NAMED = new Set(
  `aliceblue antiquewhite aqua aquamarine azure beige bisque black blanchedalmond blue
  blueviolet brown burlywood cadetblue chartreuse chocolate coral cornflowerblue cornsilk
  crimson cyan darkblue darkcyan darkgoldenrod darkgray darkgreen darkgrey darkkhaki
  darkmagenta darkolivegreen darkorange darkorchid darkred darksalmon darkseagreen
  darkslateblue darkslategray darkslategrey darkturquoise darkviolet deeppink deepskyblue
  dimgray dimgrey dodgerblue firebrick floralwhite forestgreen fuchsia gainsboro ghostwhite
  gold goldenrod gray green greenyellow grey honeydew hotpink indianred indigo ivory khaki
  lavender lavenderblush lawngreen lemonchiffon lightblue lightcoral lightcyan
  lightgoldenrodyellow lightgray lightgreen lightgrey lightpink lightsalmon lightseagreen
  lightskyblue lightslategray lightslategrey lightsteelblue lightyellow lime limegreen linen
  magenta maroon mediumaquamarine mediumblue mediumorchid mediumpurple mediumseagreen
  mediumslateblue mediumspringgreen mediumturquoise mediumvioletred midnightblue mintcream
  mistyrose moccasin navajowhite navy oldlace olive olivedrab orange orangered orchid
  palegoldenrod palegreen paleturquoise palevioletred papayawhip peachpuff peru pink plum
  powderblue purple rebeccapurple red rosybrown royalblue saddlebrown salmon sandybrown
  seagreen seashell sienna silver skyblue slateblue slategray slategrey snow springgreen
  steelblue tan teal thistle tomato turquoise violet wheat white whitesmoke yellow
  yellowgreen transparent
  accentcolor accentcolortext activetext buttonborder buttonface buttontext canvas
  canvastext field fieldtext graytext highlight highlighttext linktext mark marktext
  selecteditem selecteditemtext visitedtext`.split(/\s+/),
)

const HEX = /#[0-9a-f]{3,8}\b/gi
const FUNCTION = /\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color|color-mix|light-dark)\(/gi

/** The colours in a CSS value: hex, colour functions, and named colours outside a token's name. */
function inValue(value: string): string[] {
  const named = value
    .replace(/--[\w-]+/g, '')
    .toLowerCase()
    .split(/[^a-z]+/)
    .filter((word) => NAMED.has(word))
  return [...(value.match(HEX) ?? []), ...(value.match(FUNCTION) ?? []), ...named]
}

/** The values of the declarations in some CSS. */
function values(css: string): string[] {
  const text = css.replace(/\/\*[\s\S]*?\*\//g, '')
  return [...text.matchAll(/(?:^|[;{])\s*[\w-]+\s*:\s*([^;{}]+)/g)].map((m) => m[1] ?? '')
}

/**
 * The colours written in a file of `src/`: in its CSS, any; in its scripts' and templates'
 * strings, hex and colour functions. Comments aren't read: an apostrophe in one isn't a quote.
 */
function coloursIn(file: string, text: string): string[] {
  const styles = /<style[^>]*>([\s\S]*?)<\/style>/gi
  const css = file.endsWith('.css')
    ? [text]
    : file.endsWith('.vue')
      ? [
          ...[...text.matchAll(styles)].map((m) => m[1] ?? ''),
          ...[...text.matchAll(/\bstyle="([^"]*)"/g)].map((m) => `{${m[1] ?? ''}}`),
        ]
      : []
  const found = css.flatMap(values).flatMap(inValue)
  if (!file.endsWith('.css')) {
    const code = text
      .replace(styles, '')
      .replace(/<!--[\s\S]*?-->|\/\*[\s\S]*?\*\//g, '')
      .replace(/(^|[^:])\/\/.*$/gm, '$1')
    for (const m of code.matchAll(/'([^'\n]*)'|"([^"\n]*)"|`([^`]*)`/g)) {
      const string = m[1] ?? m[2] ?? m[3] ?? ''
      found.push(...(string.match(HEX) ?? []), ...(string.match(FUNCTION) ?? []))
    }
  }
  return [...new Set(found)]
}

describe('a colour', () => {
  it('is found in a component, a stylesheet or a script, and a token is not', () => {
    expect(coloursIn('A.vue', '<template><p style="color: red">x</p></template>')).toEqual(['red'])
    expect(coloursIn('A.vue', '<style scoped>\n.a { background: #fff; }\n</style>')).toEqual([
      '#fff',
    ])
    expect(coloursIn('A.vue', '<style>.a { border: 1px solid Canvas }</style>')).toEqual(['canvas'])
    expect(coloursIn('a.css', '.a { box-shadow: 0 1px rgb(0 0 0 / 0.1) }')).toEqual(['rgb('])
    expect(
      coloursIn('a.css', '.a { color: color-mix(in srgb, var(--text), var(--danger)) }'),
    ).toEqual(['color-mix('])
    expect(coloursIn('a.ts', "const fill = '#ce2283'")).toEqual(['#ce2283'])
    expect(
      coloursIn('A.vue', '<template><b :style="{ color: `hsl(0 0% 0%)` }" /></template>'),
    ).toEqual(['hsl('])
    for (const [file, text] of [
      ['A.vue', '<style>.a { color: var(--text); box-shadow: var(--shadow-card) }</style>'],
      ['A.vue', '<style>.a { background: var(--surface-tan) }</style>'],
      ['a.css', '.a { color: currentColor; background: inherit }'],
      ['A.vue', '<style>#add { color: var(--text) }</style>'],
      ['a.ts', "app.mount('#app') // the app's #ce2283, in a comment"],
      ['a.ts', "/* OScope's #b41d73 */ const a = 'it's'"],
      ['A.vue', "<template><!-- the look's #fbe9f3 --><p>it's</p></template>"],
      ['a.ts', "router.push('#/dev/gallery')"],
    ] as const) {
      expect(coloursIn(file, text), text).toEqual([])
    }
  })

  it('is written nowhere in the app but tokens.css', () => {
    // The tokens, where colours are written; and their reader, whose messages name the
    // functions it reads.
    const sources = import.meta.glob<string>(
      [
        '/src/**/*.{ts,vue,css}',
        '!/src/**/*.test.ts',
        '!/src/theme/tokens.css',
        '!/src/theme/css.ts',
      ],
      { query: '?raw', import: 'default', eager: true },
    )
    const files = Object.keys(sources)
    expect(files).toContain('/src/theme/base.css')
    expect(files).toContain('/src/ui/Button.vue')
    const written = Object.entries(sources).flatMap(([file, text]) =>
      coloursIn(file, text).map((colour) => `${file}: ${colour}`),
    )
    expect(written).toEqual([])
  })
})
