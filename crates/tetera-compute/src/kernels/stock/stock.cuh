// What the stock kernels share (P1.14): their integer types, a thread's place in a
// two-dimensional launch, and a Bayer site's channel. Ported from Tetera's `bayer.cu` and
// `demosaic.cuh`.
//
// A raster is read from pitched rows: row y starts `stride` samples after row y - 1, as
// tetera-node-api's images and the GPU's buffers hold them. What a kernel writes is packed.
//
// A Bayer pattern is given as its first site's place (ox, oy) in an RGGB tile: RGGB (0, 0),
// GRBG (1, 0), GBRG (0, 1) and BGGR (1, 1). A site's channel is then 0 red, 1 green on a red
// row, 2 green on a blue row and 3 blue, as tetera-core's `BayerPattern::channel_at` says.

#pragma once

typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef unsigned long long u64;

// The column this thread works on.
__device__ __forceinline__ u32 thread_x()
{
    return blockIdx.x * blockDim.x + threadIdx.x;
}

// The row this thread works on.
__device__ __forceinline__ u32 thread_y()
{
    return blockIdx.y * blockDim.y + threadIdx.y;
}

// The channel of the site at column x, row y, of a pattern whose first site is (ox, oy).
__device__ __forceinline__ int bayer_channel(int x, int y, int ox, int oy)
{
    return ((y + oy) & 1) * 2 + ((x + ox) & 1);
}
