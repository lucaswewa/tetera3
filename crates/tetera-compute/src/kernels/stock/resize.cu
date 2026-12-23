// Resizing (P1.14): each output pixel a weighted sum of a window of input pixels, its weights
// from two tables made on the host, one for each axis: area averaging to shrink, bilinear to
// enlarge. Ported from Tetera's `resize.cu`. The CPU twin is tetera-imaging's `resize`,
// which uses the same tables and the same sums; built with TETERA_BROKEN, it has a fault for
// the twin tests to catch.
//
// A table gives each output column (or row) the first input it reads and `taps` weights in
// 1/16384ths, which sum to 16,384. Across, a sum of weights times samples stays under 2^30,
// in 32 bits; down, the sum of those times the row's weights needs 64. As each axis's
// weights sum to 2^14, the result is rounded once, by 2^28. The windows lie inside the
// input: the host checked them.

#include "stock.cuh"

template <typename T>
__device__ __forceinline__ void resize(T* out, const T* in, u32 stride, u32 channels,
                                       u32 out_width, u32 out_height, const u32* x_start,
                                       const u16* x_weights, u32 x_taps, const u32* y_start,
                                       const u16* y_weights, u32 y_taps, u32 most)
{
    u32 x = thread_x(), y = thread_y();
    if (x >= out_width || y >= out_height) {
        return;
    }
    u32 xs = x_start[x], ys = y_start[y];
    const u16* wx = x_weights + (u64)x * x_taps;
    const u16* wy = y_weights + (u64)y * y_taps;
    T* pixel = out + ((u64)y * out_width + x) * channels;
    for (u32 c = 0; c < channels; ++c) {
        u64 sum = 0;
        for (u32 a = 0; a < y_taps; ++a) {
            const T* window = in + (u64)(ys + a) * stride + (u64)xs * channels + c;
            u32 across = 0;
            for (u32 b = 0; b < x_taps; ++b) {
                across += (u32)wx[b] * (u32)window[(u64)b * channels];
            }
            sum += (u64)across * wy[a];
        }
#ifdef TETERA_BROKEN
        // Broken on purpose: the sum cut, not rounded.
        u64 value = sum >> 28;
#else
        u64 value = (sum + (1ull << 27)) >> 28;
#endif
        pixel[c] = (T)(value < most ? value : most);
    }
}

extern "C" __global__ void resize_u8(u8* out, const u8* in, u32 stride, u32 channels,
                                     u32 out_width, u32 out_height, const u32* x_start,
                                     const u16* x_weights, u32 x_taps, const u32* y_start,
                                     const u16* y_weights, u32 y_taps)
{
    resize<u8>(out, in, stride, channels, out_width, out_height, x_start, x_weights, x_taps,
               y_start, y_weights, y_taps, 0xFFu);
}

extern "C" __global__ void resize_u16(u16* out, const u16* in, u32 stride, u32 channels,
                                      u32 out_width, u32 out_height, const u32* x_start,
                                      const u16* x_weights, u32 x_taps, const u32* y_start,
                                      const u16* y_weights, u32 y_taps)
{
    resize<u16>(out, in, stride, channels, out_width, out_height, x_start, x_weights, x_taps,
                y_start, y_weights, y_taps, 0xFFFFu);
}
