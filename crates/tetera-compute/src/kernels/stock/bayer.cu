// Bayer mosaics (P1.14): binning, keeping the pattern, and the half-resolution superpixel,
// from sites of a byte or a word. Ported from Tetera's `bayer.cu`. Their CPU twins are
// tetera-imaging's `bin` and `superpixel`, which the stock nodes' twin tests hold them to,
// bit for bit; built with TETERA_BROKEN, each has a fault for those tests to catch.

#include "stock.cuh"

// Binning by `factor`. Site (x, y) of the result, out_width × out_height of the same
// pattern, stands for the factor × factor sites of its colour in a block of tiles: rows
// 2 (ty + j) + dy and columns 2 (tx + i) + dx, (dx, dy) being its place in its own tile and
// (tx, ty) the block's first tile. Their sum is taken in 32 bits; their mean is
// (sum + n / 2) / n, n = factor², which rounds halves up. Either is saturated at `most`, the
// sites' largest value.
template <typename S>
__device__ __forceinline__ void bin(S* out, const S* in, u32 stride, u32 out_width,
                                    u32 out_height, u32 factor, u32 mean, u32 most)
{
    u32 x = thread_x(), y = thread_y();
    if (x >= out_width || y >= out_height) {
        return;
    }
    u32 dx = x & 1, dy = y & 1;
    u32 tx = (x >> 1) * factor, ty = (y >> 1) * factor;
    u32 sum = 0;
    for (u32 j = 0; j < factor; ++j) {
        const S* sites = in + (u64)(2 * (ty + j) + dy) * stride;
        for (u32 i = 0; i < factor; ++i) {
            sum += sites[2 * (tx + i) + dx];
        }
    }
    u32 n = factor * factor;
#ifdef TETERA_BROKEN
    // Broken on purpose: the mean rounded down.
    u32 value = mean ? sum / n : sum;
#else
    u32 value = mean ? (sum + n / 2) / n : sum;
#endif
    out[(u64)y * out_width + x] = (S)(value < most ? value : most);
}

extern "C" __global__ void bin_u8(u8* out, const u8* in, u32 stride, u32 out_width,
                                  u32 out_height, u32 factor, u32 mean)
{
    bin<u8>(out, in, stride, out_width, out_height, factor, mean, 0xFFu);
}

extern "C" __global__ void bin_u16(u16* out, const u16* in, u32 stride, u32 out_width,
                                   u32 out_height, u32 factor, u32 mean)
{
    bin<u16>(out, in, stride, out_width, out_height, factor, mean, 0xFFFFu);
}

// The superpixel: an RGB pixel of words for each whole 2 × 2 tile, out_width × out_height of
// them, an odd last column or row left out: the tile's red, the mean of its two greens
// rounding halves up, (g1 + g2 + 1) >> 1, and its blue.
template <typename S>
__device__ __forceinline__ void superpixel(u16* out, const S* in, u32 stride, u32 out_width,
                                           u32 out_height, int ox, int oy)
{
    u32 x = thread_x(), y = thread_y();
    if (x >= out_width || y >= out_height) {
        return;
    }
    u32 sites[4];
    for (int dy = 0; dy < 2; ++dy) {
        const S* tile = in + (u64)(2 * y + dy) * stride + 2 * x;
        for (int dx = 0; dx < 2; ++dx) {
            sites[bayer_channel(dx, dy, ox, oy)] = tile[dx];
        }
    }
    u16* pixel = out + ((u64)y * out_width + x) * 3;
    pixel[0] = (u16)sites[0];
#ifdef TETERA_BROKEN
    // Broken on purpose: the greens' mean rounded down.
    pixel[1] = (u16)((sites[1] + sites[2]) >> 1);
#else
    pixel[1] = (u16)((sites[1] + sites[2] + 1) >> 1);
#endif
    pixel[2] = (u16)sites[3];
}

extern "C" __global__ void superpixel_u8(u16* out, const u8* in, u32 stride, u32 out_width,
                                         u32 out_height, int ox, int oy)
{
    superpixel<u8>(out, in, stride, out_width, out_height, ox, oy);
}

extern "C" __global__ void superpixel_u16(u16* out, const u16* in, u32 stride, u32 out_width,
                                          u32 out_height, int ox, int oy)
{
    superpixel<u16>(out, in, stride, out_width, out_height, ox, oy);
}
