// The calibration targets' tiles on the GPU (P3.08): tetera-sim-sample's `targets`, the CPU
// twin, in the same order of operations. Ported from Tetera's `target.cu`, which lit a
// sensor's pixels through a target and blurred it there; here a tile of a level's pixels is
// drawn, as `he.cu` draws the H&E model's, and the camera's own kernels blur and light it.
// Tetera's checkerboard, a later phase's, is left out.
//
// Positions are doubles until they are taken from the target's centre; the rest is single
// precision, as on the CPU. NVRTC compiles without fused multiply-adds, so only `expf` and
// `powf` can differ from the CPU's, by their last bits.
//
// TETERA_BROKEN, for the twin tests alone: the micrometer's lines along x fall half a pitch
// off, and the chart's patches take the colour of the patch beside them.

#include "sim.cuh"

#define MICROMETER_PITCH 10.0
#define MICROMETER_LINE 1.0
#define MICROMETER_LINE_T 0.05
#define MICROMETER_HALF 1000.0
#define CHART_COLUMNS 6
#define CHART_ROWS 4
#define PATCH 150.0
#define PATCH_PITCH 180.0

// A target's tile to draw: the level's pixel, the target's centre, the tile's first pixel and
// size, which target (0 the micrometer, 1 the colour chart), the blur its pixels' own width
// adds, the share of its depth the tile takes, and the chart's patches, row by row.
struct Target {
    double pixel;
    double cx, cy;
    i64 first_x, first_y;
    u32 width, height;
    u32 kind;
    float sigma;
    float share;
    float chart[72];
    u32 pad;
};

// The error function, by Abramowitz and Stegun's 7.1.26, as `targets::erf`.
__device__ float erf_as(float x)
{
    float a = fabsf(x);
    float t = 1.0f / (1.0f + 0.3275911f * a);
    float poly = ((((1.0614054f * t - 1.453152f) * t + 1.4214138f) * t - 0.28449674f) * t
        + 0.2548296f) * t;
    float y = 1.0f - poly * expf(-a * a);
    return x < 0.0f ? -y : y;
}

// The normal distribution's cumulative at `z`, as `targets::phi`.
__device__ float phi(float z)
{
    return 0.5f * (1.0f + erf_as(z * 0.70710678f));
}

// How much of a band `half` µm either side of its middle a point `d` µm from that middle
// sees, blurred by `sigma`, as `targets::band`.
__device__ float band(float d, float half, float sigma)
{
    return phi((d + half) / sigma) - phi((d - half) / sigma);
}

// `targets::transmittance`: target `kind`'s at (`rx`, `ry`) µm from its centre, blurred by
// `sigma`, into `t`.
__device__ void transmittance(const Target* target, float rx, float ry, float* t)
{
    float sigma = target->sigma;
    t[0] = 1.0f;
    t[1] = 1.0f;
    t[2] = 1.0f;
    if (target->kind == 0u) {
        float reach = (float)(MICROMETER_HALF + 0.5);
        if (fabsf(rx) > reach || fabsf(ry) > reach) {
            return;
        }
        float pitch = (float)MICROMETER_PITCH;
#ifdef TETERA_BROKEN
        float dx = rx - pitch * roundf(rx / pitch) + pitch / 2.0f;
#else
        float dx = rx - pitch * roundf(rx / pitch);
#endif
        float dy = ry - pitch * roundf(ry / pitch);
        float half = (float)MICROMETER_LINE / 2.0f;
        float line = 1.0f - (float)MICROMETER_LINE_T;
        float tx = 1.0f - line * band(dx, half, sigma);
        float ty = 1.0f - line * band(dy, half, sigma);
        float v = tx * ty;
        t[0] = v;
        t[1] = v;
        t[2] = v;
    } else {
        float pitch = (float)PATCH_PITCH;
        float i = fminf(fmaxf(roundf(rx / pitch + 2.5f), 0.0f), (float)(CHART_COLUMNS - 1));
        float j = fminf(fmaxf(roundf(ry / pitch + 1.5f), 0.0f), (float)(CHART_ROWS - 1));
        float dx = rx - (i - 2.5f) * pitch;
        float dy = ry - (j - 1.5f) * pitch;
        float half = (float)PATCH / 2.0f;
        float b = band(dx, half, sigma) * band(dy, half, sigma);
        int p = (int)j * CHART_COLUMNS + (int)i;
#ifdef TETERA_BROKEN
        p = (int)j * CHART_COLUMNS + ((int)i + 1) % CHART_COLUMNS;
#endif
        for (int c = 0; c < 3; c++) {
            t[c] = 1.0f + (target->chart[3 * p + c] - 1.0f) * b;
        }
    }
}

// Each pixel of a target's tile: its transmittance at its middle, raised to the share of the
// target's depth the tile takes.
extern "C" __global__ void target_tile(float* out, const Target target)
{
    u32 col = thread_x(), row = thread_y();
    if (col >= target.width || row >= target.height) {
        return;
    }
    double x = ((double)(target.first_x + (i64)col) + 0.5) * target.pixel;
    double y = ((double)(target.first_y + (i64)row) + 0.5) * target.pixel;
    float rx = (float)(x - target.cx);
    float ry = (float)(y - target.cy);
    float t[3];
    transmittance(&target, rx, ry, t);
    float* o = out + 3 * ((u64)row * target.width + col);
    for (int c = 0; c < 3; c++) {
        o[c] = target.share < 1.0f ? powf(t[c], target.share) : t[c];
    }
}
