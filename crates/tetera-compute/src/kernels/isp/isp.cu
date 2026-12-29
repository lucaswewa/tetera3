// The ISP's colour and denoising (P3.07): a white balance, a colour matrix, the temporal
// mean's step and the bilateral filter, on pitched rows of bytes or words. Ported from
// Tetera's `isp.cu`, its colour, and `denoise.cu`, which were of words alone. The CPU twins
// are tetera-imaging's `colour` and `denoise`, which do the same integer arithmetic, so the
// two agree bit for bit. Built with TETERA_BROKEN, each has a fault for the twin tests to
// catch.
//
// Each reads its frame from rows `stride` samples apart, and writes its result packed:
// `samples` a row, which is the width times the channels.

typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef unsigned long long u64;
typedef long long i64;

// The sample of a row, or the pixel, this thread works on.
__device__ __forceinline__ u32 thread_x()
{
    return blockIdx.x * blockDim.x + threadIdx.x;
}

// The row this thread works on.
__device__ __forceinline__ u32 thread_y()
{
    return blockIdx.y * blockDim.y + threadIdx.y;
}

// Index i mirrored into 0..n without repeating the edge: −1 reads 1, and n reads n − 2.
__device__ __forceinline__ int mirror(int i, int n)
{
#ifdef TETERA_BROKEN
    // Broken on purpose: the edge repeated, not mirrored.
    return i < 0 ? 0 : (i >= n ? n - 1 : i);
#else
    i = i < 0 ? -i : i;
    return i >= n ? 2 * (n - 1) - i : i;
#endif
}

// The colour of sample s of row y, 0 red, 1 green, 2 blue: an RGB image's by its channel, a
// mosaic's by where its red site is in the 2 × 2 tile, its blue across from it each way.
__device__ __forceinline__ u32 colour_at(u32 s, u32 y, u32 rgb, u32 red_x, u32 red_y)
{
    if (rgb) {
        return s % 3u;
    }
#ifdef TETERA_BROKEN
    // Broken on purpose: every row coloured as the first.
    y = red_y;
#endif
    bool across = (s & 1u) == red_x, down = (y & 1u) == red_y;
    return across && down ? 0u : (!across && !down ? 2u : 1u);
}

// Sample s of row y times its colour's gain, in 1/4096ths, rounded halves up and clamped to
// `max`, at most the largest a T holds: the flat field's arithmetic, in 32 bits.
template <typename T>
__device__ __forceinline__ void balance(T* out, const T* in, u32 stride, const u16* gains,
                                        u32 samples, u32 height, u32 max, u32 rgb, u32 red_x,
                                        u32 red_y)
{
    u32 s = thread_x(), y = thread_y();
    if (s >= samples || y >= height) {
        return;
    }
    u32 v = in[(u64)y * stride + s];
    u32 g = gains[colour_at(s, y, rgb, red_x, red_y)];
    u32 x = (v * g + 2048u) >> 12;
    out[(u64)y * samples + s] = (T)(x < max ? x : max);
}

extern "C" __global__ void balance_u8(u8* out, const u8* in, u32 stride, const u16* gains,
                                      u32 samples, u32 height, u32 max, u32 rgb, u32 red_x,
                                      u32 red_y)
{
    balance<u8>(out, in, stride, gains, samples, height, max, rgb, red_x, red_y);
}

extern "C" __global__ void balance_u16(u16* out, const u16* in, u32 stride, const u16* gains,
                                       u32 samples, u32 height, u32 max, u32 rgb, u32 red_x,
                                       u32 red_y)
{
    balance<u16>(out, in, stride, gains, samples, height, max, rgb, red_x, red_y);
}

// Pixel x of row y, RGB, through the matrix `m`, row by row in 1/16384ths, each entry an
// integer that a float holds exactly: each colour's sum in 64 bits, rounded halves up by an
// arithmetic shift, and clamped to 0..max.
template <typename T>
__device__ __forceinline__ void colour_matrix(T* out, const T* in, u32 stride, const float* m,
                                              u32 width, u32 height, u32 max)
{
    u32 x = thread_x(), y = thread_y();
    if (x >= width || y >= height) {
        return;
    }
    const T* p = in + (u64)y * stride + 3u * x;
    i64 v[3] = {(i64)p[0], (i64)p[1], (i64)p[2]};
    for (int c = 0; c < 3; ++c) {
        i64 sum = (i64)m[3 * c] * v[0] + (i64)m[3 * c + 1] * v[1] + (i64)m[3 * c + 2] * v[2];
#ifdef TETERA_BROKEN
        // Broken on purpose: cut, not rounded.
        i64 r = sum >> 14;
#else
        i64 r = (sum + 8192) >> 14;
#endif
        r = r < 0 ? 0 : (r > (i64)max ? (i64)max : r);
        out[((u64)y * width + x) * 3u + c] = (T)r;
    }
}

extern "C" __global__ void colour_matrix_u8(u8* out, const u8* in, u32 stride, const float* m,
                                            u32 width, u32 height, u32 max)
{
    colour_matrix<u8>(out, in, stride, m, width, height, max);
}

extern "C" __global__ void colour_matrix_u16(u16* out, const u16* in, u32 stride,
                                             const float* m, u32 width, u32 height, u32 max)
{
    colour_matrix<u16>(out, in, stride, m, width, height, max);
}

// One frame into the temporal mean's window: each sample's sum gains the frame's and, where
// the window is `full`, loses the oldest frame's, which `slot` holds and the new frame
// replaces; `out` is the mean over `n` frames, rounded halves up. The sums and the slot are
// packed, `samples` a row.
template <typename T>
__device__ __forceinline__ void temporal(T* out, u32* sums, T* slot, const T* in, u32 stride,
                                         u32 samples, u32 height, u32 full, u32 n)
{
    u32 s = thread_x(), y = thread_y();
    if (s >= samples || y >= height) {
        return;
    }
    u64 at = (u64)y * samples + s;
    u32 v = in[(u64)y * stride + s];
    u32 sum = sums[at] + v - (full ? (u32)slot[at] : 0u);
    sums[at] = sum;
    slot[at] = (T)v;
#ifdef TETERA_BROKEN
    // Broken on purpose: cut, not rounded.
    out[at] = (T)(sum / n);
#else
    out[at] = (T)((sum + n / 2u) / n);
#endif
}

extern "C" __global__ void temporal_u8(u8* out, u32* sums, u8* slot, const u8* in, u32 stride,
                                       u32 samples, u32 height, u32 full, u32 n)
{
    temporal<u8>(out, sums, slot, in, stride, samples, height, full, n);
}

extern "C" __global__ void temporal_u16(u16* out, u32* sums, u16* slot, const u16* in,
                                        u32 stride, u32 samples, u32 height, u32 full, u32 n)
{
    temporal<u16>(out, sums, slot, in, stride, samples, height, full, n);
}

// Pixel x of row y through the bilateral filter: each neighbour within `radius` weighs its
// spatial weight times the range weight of its difference from the pixel, both in 1/32768ths
// from the tables, summed in 64 bits; each channel is the weighted mean, rounded halves up.
// An RGB pixel's difference is (|ΔR| + 2|ΔG| + |ΔB|) / 4; a grey one's, |Δ|.
template <typename T>
__device__ __forceinline__ void bilateral(T* out, const T* in, u32 stride, u32 width,
                                          u32 height, u32 channels, u32 radius,
                                          const u16* spatial, const u16* range)
{
    u32 x = thread_x(), y = thread_y();
    if (x >= width || y >= height) {
        return;
    }
    const T* centre = in + (u64)y * stride + x * channels;
    u64 acc[3] = {0, 0, 0};
    u64 total = 0;
    int r = (int)radius, side = 2 * r + 1;
    for (int dy = -r; dy <= r; ++dy) {
        int ny = mirror((int)y + dy, (int)height);
        for (int dx = -r; dx <= r; ++dx) {
            int nx = mirror((int)x + dx, (int)width);
            const T* p = in + (u64)ny * stride + (u64)nx * channels;
            u32 d;
            if (channels == 3) {
                d = (u32)(abs((int)p[0] - (int)centre[0]) + 2 * abs((int)p[1] - (int)centre[1])
                          + abs((int)p[2] - (int)centre[2]))
                    / 4u;
            } else {
                d = (u32)abs((int)p[0] - (int)centre[0]);
            }
            u64 w = (u64)spatial[(dy + r) * side + dx + r] * (u64)range[d];
            total += w;
            for (u32 c = 0; c < channels; ++c) {
                acc[c] += w * (u64)p[c];
            }
        }
    }
    for (u32 c = 0; c < channels; ++c) {
        out[((u64)y * width + x) * channels + c] = (T)((acc[c] + total / 2) / total);
    }
}

extern "C" __global__ void bilateral_u8(u8* out, const u8* in, u32 stride, u32 width,
                                        u32 height, u32 channels, u32 radius,
                                        const u16* spatial, const u16* range)
{
    bilateral<u8>(out, in, stride, width, height, channels, radius, spatial, range);
}

extern "C" __global__ void bilateral_u16(u16* out, const u16* in, u32 stride, u32 width,
                                         u32 height, u32 channels, u32 radius,
                                         const u16* spatial, const u16* range)
{
    bilateral<u16>(out, in, stride, width, height, channels, radius, spatial, range);
}
