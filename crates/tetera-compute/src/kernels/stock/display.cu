// The display transform (P1.14): black and white levels, then a tone curve, to bytes, as a
// lookup table of 65,536 entries for each channel, made on the host. Ported from Tetera's
// `display.cu`. The CPU twin is tetera-imaging's `display`, which looks values up in the
// same tables; built with TETERA_BROKEN, it has a fault for the twin tests to catch.

#include "stock.cuh"

// Sample s of row y, of a row of `samples` interleaved samples of `channels`: looked up in
// its channel's table, and written packed.
template <typename T>
__device__ __forceinline__ void display(u8* out, const T* in, u32 stride, u32 samples,
                                        u32 height, u32 channels, const u8* tables)
{
    u32 s = thread_x(), y = thread_y();
    if (s >= samples || y >= height) {
        return;
    }
#ifdef TETERA_BROKEN
    // Broken on purpose: every channel looked up in the first one's table.
    u32 c = 0;
#else
    u32 c = s % channels;
#endif
    u32 value = in[(u64)y * stride + s];
    out[(u64)y * samples + s] = tables[(u64)c * 65536 + value];
}

extern "C" __global__ void display_u8(u8* out, const u8* in, u32 stride, u32 samples,
                                      u32 height, u32 channels, const u8* tables)
{
    display<u8>(out, in, stride, samples, height, channels, tables);
}

extern "C" __global__ void display_u16(u8* out, const u16* in, u32 stride, u32 samples,
                                       u32 height, u32 channels, const u8* tables)
{
    display<u16>(out, in, stride, samples, height, channels, tables);
}
