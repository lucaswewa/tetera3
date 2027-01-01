// A deep-zoom picture's descriptor (P4.09): P4.04's read, its size, tiles, overlap and format;
// one that isn't a deep-zoom picture's, or lacks what it must say, refused, saying what is wrong;
// and where its tiles are, beside it.
import { describe, expect, it } from 'vitest'
import { readDescriptor, tileUrl, tilesFolder, topLevel } from './descriptor'
import { dzi } from './testing'

describe('a deep-zoom descriptor', () => {
  it('says the picture’s size and its tiles’ side, overlap and format, as P4.04 writes it', () => {
    expect(readDescriptor(dzi(3000, 2000))).toEqual({
      width: 3000,
      height: 2000,
      tileSize: 254,
      overlap: 1,
      format: 'jpeg',
    })
    // Without the namespace, and with its format in capitals: the same.
    expect(
      readDescriptor(
        '<Image Format="JPEG" Overlap="0" TileSize="256"><Size Width="5" Height="7"/></Image>',
      ),
    ).toEqual({ width: 5, height: 7, tileSize: 256, overlap: 0, format: 'jpeg' })
  })

  it('refuses one that isn’t a deep-zoom picture’s, saying what is wrong with it', () => {
    const refused = (text: string) => {
      try {
        readDescriptor(text)
      } catch (error) {
        return (error as Error).message
      }
      throw new Error('it was read')
    }
    expect(refused('not XML at all <')).toBe('its descriptor isn’t a deep-zoom picture’s')
    expect(refused('<Collection/>')).toBe('its descriptor isn’t a deep-zoom picture’s')
    expect(refused('<Image Format="jpeg" Overlap="1" TileSize="254"/>')).toBe(
      'its descriptor gives no size',
    )
    const image = (attributes: string, size = 'Width="5" Height="7"') =>
      `<Image ${attributes}><Size ${size}/></Image>`
    expect(refused(image('Overlap="1" TileSize="254"'))).toBe('its tiles’ format is missing')
    expect(refused(image('Format="../x" Overlap="1" TileSize="254"'))).toBe(
      'its tiles’ format is “../x”',
    )
    expect(refused(image('Format="jpeg" Overlap="1"'))).toBe('its TileSize is missing')
    expect(refused(image('Format="jpeg" Overlap="-1" TileSize="254"'))).toBe('its Overlap is “-1”')
    expect(refused(image('Format="jpeg" Overlap="1" TileSize="254"', 'Width="0" Height="7"'))).toBe(
      'its Width is “0”',
    )
    expect(
      refused(image('Format="jpeg" Overlap="1" TileSize="254"', 'Width="5" Height="7.5"')),
    ).toBe('its Height is “7.5”')
  })

  it('finds its tiles beside it, in the folder named for it', () => {
    const at = new URL('http://tetera.test/api/v1/captures/abc/artifacts/mosaic.dzi?x=1#y')
    const folder = tilesFolder(at)
    expect(folder.href).toBe('http://tetera.test/api/v1/captures/abc/artifacts/mosaic_files/')
    expect(tileUrl(folder, 12, 3, 1, 'jpeg')).toBe(
      'http://tetera.test/api/v1/captures/abc/artifacts/mosaic_files/12/3_1.jpeg',
    )
    // A name without an extension keeps all of it.
    expect(tilesFolder(new URL('http://tetera.test/a/pyramid')).href).toBe(
      'http://tetera.test/a/pyramid_files/',
    )
  })

  it('has a top level for the picture itself, each below halved down to a pixel', () => {
    expect(topLevel({ width: 1, height: 1 })).toBe(0)
    expect(topLevel({ width: 254, height: 100 })).toBe(8)
    expect(topLevel({ width: 256, height: 100 })).toBe(8)
    expect(topLevel({ width: 257, height: 100 })).toBe(9)
    expect(topLevel({ width: 700, height: 500 })).toBe(10)
    expect(topLevel({ width: 2000, height: 3000 })).toBe(12)
  })
})
