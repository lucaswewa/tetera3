// What the simulator's kernels share (P1.22): their integer types, a thread's place in a
// launch, and the procedural noise of tetera-sim-sample's `noise` module, in its order of
// operations, so that the GPU's values are the CPU's. Ported from Tetera's `noise.cuh` and
// the noise of its `he.cu`.
//
// Positions are µm, as doubles: each is split into its lattice cell and the offset within it
// in double precision, and everything after is single precision, as on the CPU. NVRTC
// compiles without fused multiply-adds (`--fmad=false`), so each product and sum rounds as
// Rust's does; only the transcendental functions (sinf, cosf, logf, powf and the rest) can
// differ from the CPU's, by their last bits.

#pragma once

typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef unsigned long long u64;
typedef long long i64;

// math.h's INFINITY and f32::MIN_POSITIVE, by their bits: NVRTC compiles without the host's
// headers.
#define INF_F __int_as_float(0x7f800000)
#define MIN_POSITIVE_F __int_as_float(0x00800000)
// std::f32::consts::PI and TAU, as f32.
#define PI_F 3.14159265358979f
#define TAU_F 6.28318530717959f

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

// --- noise.rs ---

// C. Wellons's "lowbias32" finaliser.
__device__ __forceinline__ u32 lowbias32(u32 x)
{
    x ^= x >> 16;
    x *= 0x7feb352dU;
    x ^= x >> 15;
    x *= 0x846ca68bU;
    x ^= x >> 16;
    return x;
}

// `noise::hash`: the lattice point (x, y, z), for the use `salt`.
__device__ __forceinline__ u32 hash3(u32 seed, u32 salt, int x, int y, int z)
{
    u32 h = lowbias32(seed ^ (salt * 0x9e3779b9U));
    h = lowbias32(h ^ (u32)x);
    h = lowbias32(h ^ (u32)y);
    h = lowbias32(h ^ (u32)z);
    return h;
}

// `noise::unit`: a hash's top 24 bits, in [0, 1).
__device__ __forceinline__ float unit_f(u32 h)
{
    return (float)(h >> 8) * (1.0f / 16777216.0f);
}

// `f32::clamp(x, 0, 1)`: a NaN stays a NaN, as Rust's does.
__device__ __forceinline__ float clamp01(float x)
{
    if (x < 0.0f) {
        x = 0.0f;
    }
    if (x > 1.0f) {
        x = 1.0f;
    }
    return x;
}

// `noise::smoothstep`.
__device__ __forceinline__ float smoothstep_f(float a, float b, float x)
{
    float t = clamp01((x - a) / (b - a));
    return t * t * (3.0f - 2.0f * t);
}

// x / wavelength, split into its lattice cell and the offset within it.
__device__ __forceinline__ void lattice(double x, double wavelength, int* cell, float* t)
{
    double f = x / wavelength;
    double c = floor(f);
    *cell = (int)(i64)c;
    *t = (float)(f - c);
}

// i32::wrapping_add.
__device__ __forceinline__ int plus(int a, int b)
{
    return (int)((u32)a + (u32)b);
}

__device__ __forceinline__ float fade(float t)
{
    return t * t * t * (t * (t * 6.0f - 15.0f) + 10.0f);
}

__device__ __forceinline__ float lerp_f(float a, float b, float t)
{
    return a + t * (b - a);
}

// The 12 gradients of improved noise without their z, `noise::GRADIENTS`, dotted with
// (dx, dy) as the CPU dots them: gx dx + gy dy.
__device__ __forceinline__ float gradient(u32 h, float dx, float dy)
{
    float gx, gy;
    switch (h % 12u) {
    case 0: gx = 1.0f; gy = 1.0f; break;
    case 1: gx = -1.0f; gy = 1.0f; break;
    case 2: gx = 1.0f; gy = -1.0f; break;
    case 3: gx = -1.0f; gy = -1.0f; break;
    case 4: case 6: gx = 1.0f; gy = 0.0f; break;
    case 5: case 7: gx = -1.0f; gy = 0.0f; break;
    case 8: case 10: gx = 0.0f; gy = 1.0f; break;
    default: gx = 0.0f; gy = -1.0f; break;
    }
    return gx * dx + gy * dy;
}

// `noise::improved`: improved noise at (x, y) µm on a lattice of `wavelength` µm.
__device__ float improved(u32 seed, u32 salt, double x, double y, double wavelength)
{
    int ix, iy;
    float tx, ty;
    lattice(x, wavelength, &ix, &tx);
    lattice(y, wavelength, &iy, &ty);
    float c00 = gradient(hash3(seed, salt, ix, iy, 0), tx, ty);
    float c10 = gradient(hash3(seed, salt, plus(ix, 1), iy, 0), tx - 1.0f, ty);
    float c01 = gradient(hash3(seed, salt, ix, plus(iy, 1), 0), tx, ty - 1.0f);
    float c11 = gradient(hash3(seed, salt, plus(ix, 1), plus(iy, 1), 0), tx - 1.0f, ty - 1.0f);
    float u = fade(tx), v = fade(ty);
    return lerp_f(lerp_f(c00, c10, u), lerp_f(c01, c11, u), v);
}

// `noise::fbm`: `octaves` of improved noise from `wavelength` µm.
__device__ float fbm(u32 seed, u32 salt, double x, double y, double wavelength, u32 octaves)
{
    float sum = 0.0f, amplitude = 1.0f;
    double w = wavelength;
    for (u32 octave = 0; octave < octaves; octave++) {
        sum += amplitude * improved(seed, salt + octave, x, y, w);
        amplitude *= 0.5f;
        w *= 0.5;
    }
    return sum;
}

// `noise::Cellular`.
struct Cellular {
    float f1, f2;
    u32 hash;
    float ox, oy;
};

// `noise::cellular`: cellular noise at (x, y) µm on cells of `cell` µm.
__device__ Cellular cellular(u32 seed, u32 salt, double x, double y, double cell)
{
    int ix, iy;
    float tx, ty;
    lattice(x, cell, &ix, &tx);
    lattice(y, cell, &iy, &ty);
    float size = (float)cell;
    Cellular best;
    best.f1 = INF_F;
    best.f2 = INF_F;
    best.hash = 0;
    best.ox = 0.0f;
    best.oy = 0.0f;
    for (int cy = -1; cy <= 1; cy++) {
        for (int cx = -1; cx <= 1; cx++) {
            u32 h = hash3(seed, salt, plus(ix, cx), plus(iy, cy), 0);
            float fx = (float)cx + unit_f(h);
            float fy = (float)cy + unit_f(lowbias32(h));
            float dx = (tx - fx) * size, dy = (ty - fy) * size;
            float d = sqrtf(dx * dx + dy * dy);
            if (d < best.f1) {
                best.f2 = best.f1;
                best.f1 = d;
                best.hash = h;
                best.ox = dx;
                best.oy = dy;
            } else if (d < best.f2) {
                best.f2 = d;
            }
        }
    }
    return best;
}
