// Demosaicing (P1.14): bilinear, and Malvar, He and Cutler's gradient-corrected linear
// interpolation (ICASSP 2004), from a Bayer mosaic of bytes or words to interleaved RGB in
// words. Ported from Tetera's `demosaic.cu` and `demosaic.cuh`. The CPU twin is
// tetera-imaging's `demosaic`, which takes the same sums, and the stock nodes' twin tests
// hold it to that, bit for bit; built with TETERA_BROKEN, it has a fault for them to catch.
//
// Each value is an integer sum of weighted sites over a power of two: 4 for bilinear, 16 for
// Malvar-He-Cutler. It is rounded, halves up, and clamped to the mosaic's full scale. Beyond
// the edges the mosaic is mirrored without repeating the edge, which keeps every site's
// colour: column -1 reads column 1.

#include "stock.cuh"

// Index i mirrored into 0..n without repeating the edge: -1 is 1, and n is n - 2. For n of
// at least 2 and a reach of 1, or of at least 3 and a reach of 2, it stays inside.
__device__ __forceinline__ int mirror(int i, int n)
{
#ifdef TETERA_BROKEN
    // Broken on purpose: the edge repeated, -1 reading 0, a site of another colour.
    if (i < 0) {
        i = -i - 1;
    }
    if (i >= n) {
        i = 2 * n - 1 - i;
    }
#else
    if (i < 0) {
        i = -i;
    }
    if (i >= n) {
        i = 2 * (n - 1) - i;
    }
#endif
    return i;
}

// A mosaic's sites, on rows `stride` sites apart, read mirrored.
template <typename S> struct Sites {
    const S* in;
    u32 stride;
    int width, height;

    __device__ __forceinline__ int at(int x, int y) const
    {
        return in[(u64)mirror(y, height) * stride + mirror(x, width)];
    }
};

// Bilinear, in quarters: the site itself; or the mean of its four nearest of a colour across
// and down, or diagonally; or of its two in the row, or in the column.
template <typename M>
__device__ __forceinline__ void bilinear_sums(const M& m, int x, int y, int c, int* rgb)
{
    int s = 4 * m.at(x, y);
    int left = m.at(x - 1, y), right = m.at(x + 1, y), up = m.at(x, y - 1), down = m.at(x, y + 1);
    int cross = left + right + up + down;
    int diagonal =
        m.at(x - 1, y - 1) + m.at(x + 1, y - 1) + m.at(x - 1, y + 1) + m.at(x + 1, y + 1);
    int in_row = 2 * (left + right);
    int in_column = 2 * (up + down);
    switch (c) {
    case 0: rgb[0] = s; rgb[1] = cross; rgb[2] = diagonal; break;
    case 3: rgb[0] = diagonal; rgb[1] = cross; rgb[2] = s; break;
    case 1: rgb[0] = in_row; rgb[1] = s; rgb[2] = in_column; break;
    default: rgb[0] = in_column; rgb[1] = s; rgb[2] = in_row; break;
    }
}

// Malvar-He-Cutler, in sixteenths: the paper's filters, doubled to whole numbers.
template <typename M>
__device__ __forceinline__ void mhc_sums(const M& m, int x, int y, int c, int* rgb)
{
    int s = m.at(x, y);
    int h1 = m.at(x - 1, y) + m.at(x + 1, y), v1 = m.at(x, y - 1) + m.at(x, y + 1);
    int h2 = m.at(x - 2, y) + m.at(x + 2, y), v2 = m.at(x, y - 2) + m.at(x, y + 2);
    int d1 = m.at(x - 1, y - 1) + m.at(x + 1, y - 1) + m.at(x - 1, y + 1) + m.at(x + 1, y + 1);
    // Green at red or blue.
    int green = 8 * s + 4 * (h1 + v1) - 2 * (h2 + v2);
    // Red or blue at the other of the two.
    int opposite = 12 * s + 4 * d1 - 3 * (h2 + v2);
    // Red or blue at green, from the row's neighbours, and from the column's.
    int along_row = 10 * s + 8 * h1 - 2 * (h2 + d1) + v2;
    int along_column = 10 * s + 8 * v1 - 2 * (v2 + d1) + h2;
    switch (c) {
    case 0: rgb[0] = 16 * s; rgb[1] = green; rgb[2] = opposite; break;
    case 3: rgb[0] = opposite; rgb[1] = green; rgb[2] = 16 * s; break;
    case 1: rgb[0] = along_row; rgb[1] = 16 * s; rgb[2] = along_column; break;
    default: rgb[0] = along_column; rgb[1] = 16 * s; rgb[2] = along_row; break;
    }
}

// sum / 2^shift, rounded halves up and clamped to 0..=most.
__device__ __forceinline__ u16 rounded(int sum, int shift, int most)
{
    if (sum < 0) {
        sum = 0;
    }
    int value = (sum + (1 << (shift - 1))) >> shift;
    return (u16)(value < most ? value : most);
}

// Pixel (x, y) of a width × height mosaic, demosaiced into out, packed.
template <typename S, bool MHC>
__device__ __forceinline__ void demosaic(u16* out, const S* in, u32 stride, int width,
                                         int height, int ox, int oy, int most)
{
    int x = (int)thread_x(), y = (int)thread_y();
    if (x >= width || y >= height) {
        return;
    }
    Sites<S> m = {in, stride, width, height};
    int c = bayer_channel(x, y, ox, oy);
    int rgb[3];
    if (MHC) {
        mhc_sums(m, x, y, c, rgb);
    } else {
        bilinear_sums(m, x, y, c, rgb);
    }
    int shift = MHC ? 4 : 2;
    u16* pixel = out + ((u64)y * width + x) * 3;
    for (int k = 0; k < 3; ++k) {
        pixel[k] = rounded(rgb[k], shift, most);
    }
}

extern "C" __global__ void demosaic_bilinear_u8(u16* out, const u8* in, u32 stride, int width,
                                                int height, int ox, int oy, int most)
{
    demosaic<u8, false>(out, in, stride, width, height, ox, oy, most);
}

extern "C" __global__ void demosaic_bilinear_u16(u16* out, const u16* in, u32 stride, int width,
                                                 int height, int ox, int oy, int most)
{
    demosaic<u16, false>(out, in, stride, width, height, ox, oy, most);
}

extern "C" __global__ void demosaic_mhc_u8(u16* out, const u8* in, u32 stride, int width,
                                           int height, int ox, int oy, int most)
{
    demosaic<u8, true>(out, in, stride, width, height, ox, oy, most);
}

extern "C" __global__ void demosaic_mhc_u16(u16* out, const u16* in, u32 stride, int width,
                                            int height, int ox, int oy, int most)
{
    demosaic<u16, true>(out, in, stride, width, height, ox, oy, most);
}
