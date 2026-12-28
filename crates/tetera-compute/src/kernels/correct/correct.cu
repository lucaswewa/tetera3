// The corrections of the sensor and the optics (P3.06): a master dark subtracted, and a
// master flat's gains applied, on pitched rows of bytes or words. Ported from Tetera's
// `isp.cu`, its dark and its flat, which launched a thread a site; these launch a thread a
// sample of a row, as the stock kernels do. The CPU twins are tetera-imaging's `correct`,
// which do the same integer arithmetic, so the two agree bit for bit. Built with
// TETERA_BROKEN, each has a fault for the twin tests to catch.
//
// Each reads its frame, and its master, from rows `stride` samples apart, and writes its
// result packed: `samples` a row, which is the width times the channels.

typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef unsigned long long u64;

// The sample of a row this thread works on.
__device__ __forceinline__ u32 thread_x()
{
    return blockIdx.x * blockDim.x + threadIdx.x;
}

// The row this thread works on.
__device__ __forceinline__ u32 thread_y()
{
    return blockIdx.y * blockDim.y + threadIdx.y;
}

// Sample s of row y, less the dark's, clamped at zero.
template <typename T>
__device__ __forceinline__ void subtract(T* out, const T* in, u32 stride, const T* dark,
                                         u32 dark_stride, u32 samples, u32 height)
{
    u32 s = thread_x(), y = thread_y();
    if (s >= samples || y >= height) {
        return;
    }
    u32 v = in[(u64)y * stride + s];
    u32 d = dark[(u64)y * dark_stride + s];
#ifdef TETERA_BROKEN
    // Broken on purpose: not clamped, so that a dark above the frame wraps around.
    out[(u64)y * samples + s] = (T)(v - d);
#else
    out[(u64)y * samples + s] = (T)(v > d ? v - d : 0u);
#endif
}

extern "C" __global__ void subtract_u8(u8* out, const u8* in, u32 stride, const u8* dark,
                                       u32 dark_stride, u32 samples, u32 height)
{
    subtract<u8>(out, in, stride, dark, dark_stride, samples, height);
}

extern "C" __global__ void subtract_u16(u16* out, const u16* in, u32 stride, const u16* dark,
                                        u32 dark_stride, u32 samples, u32 height)
{
    subtract<u16>(out, in, stride, dark, dark_stride, samples, height);
}

// Sample s of row y times its gain, in 1/4096ths, rounded halves up and clamped to `max`,
// which is at most the largest a T holds. The product of two 16-bit values, and the half,
// fit 32 bits.
template <typename T>
__device__ __forceinline__ void flatten(T* out, const T* in, u32 stride, const u16* gains,
                                        u32 gains_stride, u32 samples, u32 height, u32 max)
{
    u32 s = thread_x(), y = thread_y();
    if (s >= samples || y >= height) {
        return;
    }
    u32 v = in[(u64)y * stride + s];
    u32 g = gains[(u64)y * gains_stride + s];
#ifdef TETERA_BROKEN
    // Broken on purpose: cut, not rounded.
    u32 x = (v * g) >> 12;
#else
    u32 x = (v * g + 2048u) >> 12;
#endif
    out[(u64)y * samples + s] = (T)(x < max ? x : max);
}

extern "C" __global__ void flatten_u8(u8* out, const u8* in, u32 stride, const u16* gains,
                                      u32 gains_stride, u32 samples, u32 height, u32 max)
{
    flatten<u8>(out, in, stride, gains, gains_stride, samples, height, max);
}

extern "C" __global__ void flatten_u16(u16* out, const u16* in, u32 stride, const u16* gains,
                                       u32 gains_stride, u32 samples, u32 height, u32 max)
{
    flatten<u16>(out, in, stride, gains, gains_stride, samples, height, max);
}
