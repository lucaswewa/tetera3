// The sensor on the GPU (P1.22): tetera-sim-camera's `sensor`, the CPU twin, in the same
// order of operations. Ported from Tetera's `sensor.cu`; binning across and down apart, the
// binning that averages, 16 bits, the read noise of a binned pixel, the mosaic's pattern and
// the frame's first site on the sensor are P1.13's.
//
// Each pixel's noise comes from integer hashes of the seed, its first site and the frame's
// number, as on the CPU. Its logarithm, cosine and exponential are CUDA's own, within their
// last bits of the CPU's: a draw near the edge of a whole count can round the other way.
//
// TETERA_BROKEN, for the twin tests alone: the read noise is drawn with the shot noise's
// salt.

#include "sim.cuh"

#define SHOT 40u
#define READ 41u
#define OFFSET 50u
#define RESPONSE 51u
#define HOT 52u

// The largest mean drawn by inversion; above it, a Gaussian.
#define POISSON_EXACT 16.0f

// The sensor, the exposure and the frame, as `kernels::sim::Sensor` packs them.
struct Sensor {
    u64 frame;
    float quantum_efficiency[3];
    float crosstalk[9];
    float full_well, read_noise, dark_current, black_level, electrons_per_count;
    float fixed_offset, fixed_response, hot_fraction, hot_dark_current;
    float ms, gain;
    u32 fixed;
    u32 seed;
    u32 width, height;
    u32 first_x, first_y;
    u32 bx, by, averaged;
    u32 px, py;
    u32 bits;
    u32 pad;
};

// `sensor::draw`: a uniform draw in (0, 1] for site (col, row) of frame `frame`, the `k`th
// for `salt`.
__device__ __forceinline__ float draw(u32 seed, u32 salt, u32 col, u32 row, u64 frame, u32 k)
{
    u32 h = hash3(seed, (salt + (k << 8)) ^ (u32)(frame >> 32), (int)col, (int)row,
                  (int)(u32)frame);
    return 1.0f - unit_f(h);
}

// `sensor::normal`: a standard normal draw, by Box–Muller.
__device__ __forceinline__ float normal(u32 seed, u32 salt, u32 col, u32 row, u64 frame)
{
    float u1 = draw(seed, salt, col, row, frame, 0u);
    float u2 = draw(seed, salt, col, row, frame, 1u);
    return sqrtf(-2.0f * logf(u1)) * cosf(TAU_F * u2);
}

// `sensor::poisson`: by inversion for a small mean, by a Gaussian above.
__device__ float poisson(u32 seed, u32 col, u32 row, u64 frame, float mean)
{
    if (mean <= 0.0f) {
        return 0.0f;
    }
    if (mean > POISSON_EXACT) {
        return fmaxf(roundf(mean + sqrtf(mean) * normal(seed, SHOT, col, row, frame)), 0.0f);
    }
    float u = draw(seed, SHOT + 1u, col, row, frame, 0u);
    float p = expf(-mean);
    float cumulative = p;
    float k = 0.0f;
    while (u > cumulative && k < 64.0f) {
        k += 1.0f;
        p *= mean / k;
        cumulative += p;
    }
    return k;
}

// `sensor::bayer`: the colour of site (col, row) of an RGGB mosaic, 0 red, 1 green, 2 blue.
__device__ __forceinline__ int bayer(u32 col, u32 row)
{
    u32 r = row & 1u, c = col & 1u;
    if (r == 0u && c == 0u) {
        return 0;
    }
    if (r == 1u && c == 1u) {
        return 2;
    }
    return 1;
}

// `sensor::expose` and `sensor::pixel`: each pixel's count from its irradiance in red, green
// and blue, a site's worth, its colour of the mosaic from the frame's first pixel.
extern "C" __global__ void sensor_expose(u16* raw, const float* rgb, const Sensor s)
{
    u32 col = thread_x(), row = thread_y();
    if (col >= s.width || row >= s.height) {
        return;
    }
    u64 k = (u64)row * s.width + col;
    int colour = bayer(col + s.px, row + s.py);
    const float* light = rgb + 3 * k;
    const float* m = s.crosstalk + 3 * colour;
    float area = (float)(s.bx * s.by);
    float irradiance = (m[0] * light[0] + m[1] * light[1] + m[2] * light[2]) * area;
    // The pixel's first site, which its noise and fixed pattern come from.
    u32 sx = s.first_x + col * s.bx, sy = s.first_y + row * s.by;
    // `sensor::fixed_at`.
    float offset = 0.0f, response = 1.0f, hot = 0.0f;
    if (s.fixed != 0u) {
        float sum = 0.0f;
        for (u32 j = 0; j < s.by; j++) {
            for (u32 i = 0; i < s.bx; i++) {
                u32 c = sx + i, r = sy + j;
                offset += s.fixed_offset * normal(s.seed, OFFSET, c, r, 0ull);
                sum += 1.0f + s.fixed_response * normal(s.seed, RESPONSE, c, r, 0ull);
                if (unit_f(hash3(s.seed, HOT, (int)c, (int)r, 0)) < s.hot_fraction) {
                    hot += s.hot_dark_current;
                }
            }
        }
        response = sum / (float)(s.bx * s.by);
    }
    float mean = irradiance * s.quantum_efficiency[colour] * response * s.ms
        + (s.dark_current * area + hot) * s.ms * 1e-3f;
#ifdef TETERA_BROKEN
    u32 read = SHOT;
#else
    u32 read = READ;
#endif
    float electrons = poisson(s.seed, sx, sy, s.frame, mean) + offset
        + s.read_noise * sqrtf(area) * normal(s.seed, read, sx, sy, s.frame);
    // Read noise may take a dark pixel below its black level; only the well has a limit.
    float well = fminf(electrons, s.full_well * area) / (float)s.averaged;
    float counts = s.black_level + well * s.gain / s.electrons_per_count;
    u16 out;
    if (s.bits == 8u) {
        out = (u16)fminf(fmaxf(roundf(counts), 0.0f), 4095.0f) >> 4;
    } else if (s.bits == 12u) {
        out = (u16)fminf(fmaxf(roundf(counts), 0.0f), 4095.0f);
    } else {
        out = (u16)fminf(fmaxf(roundf(counts * 16.0f), 0.0f), 65535.0f);
    }
    raw[k] = out;
}
