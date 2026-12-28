// The frame's field on the GPU (P1.22): tetera-sim-camera's `field`, `optics` and `light`,
// the CPU twin, in the same order of operations. Ported from Tetera's `field.cu`; the three
// box blurs, the margin drawn for the blur, the levels' weights over a padded plane, and the
// path each pixel averages as the stage moves are P1.13's; a camera turned on its mount, read
// along that path, and the dust on the optics are P3.08's.
//
// A plane is red, green and blue, three floats a pixel, row by row. The blurs are the CPU's
// arithmetic exactly, sum for sum, so a blurred plane is the CPU's to the bit; the density's
// logarithm and the light's power are CUDA's own, within their last bits of the CPU's.
//
// TETERA_BROKEN, for the twin tests alone: the path's bilinear reads half a pixel off, the
// Gaussian's rows are a pixel off, the box blur starts a repeat of its edge short, each
// level's weight ignores the levels' spacing, the light's twist turns the other way, and the
// dust's shadows are twice as wide.

#include "sim.cuh"

// The path each pixel of a padded frame averages as the stage moves, or where it looks as
// the camera is turned on its mount (`field.rs`'s `transmitted`): where the frame lies, a
// column's step and a row's on the slide, where the grid it reads lies, and the motion.
struct Path {
    double x, y;
    double ax, ay;
    double bx, by;
    double ox, oy;
    double q;
    double vx, vy;
    double exposure;
    double line_time;
    double margin;
    u32 width, height;
    u32 grid_width, grid_height;
    u32 samples;
    u32 pad;
};

// How a blurred plane adds its density to the frame's (`field.rs`'s `add_density`): the
// frame's size, the plane's width and margin, and the level's weight.
struct Density {
    u32 width, height;
    u32 padded, margin;
    float level, inv_step;
    u32 lowest, highest;
    u32 weighted, pad;
};

// The most specks of dust on the optics a frame's light takes.
#define MOST_SPECKS 16

// The light over the frame (`Light::at` at `Framing::place`): where the frame lies on the
// sensor, the light, and the dust on the optics, each speck its middle's x and y on the
// sensor and its radius, in sites, and how much of the light it stops at its middle.
struct Light {
    double first_x, first_y;
    double binning;
    double sensor_w, sensor_h;
    float intensity, unevenness, vignetting;
    float warmth[3];
    u32 width, height;
    u32 specks;
    float speck[4 * MOST_SPECKS];
    u32 pad;
};

// i64::clamp(v, 0, n - 1).
__device__ __forceinline__ i64 clamp_index(i64 v, i64 n)
{
    return v < 0 ? 0 : (v > n - 1 ? n - 1 : v);
}

// `field.rs`'s `bilinear`: `plane` at (x, y) in its pixels, held at its edges.
__device__ void bilinear(const float* plane, u32 w, u32 h, double x, double y, float* out)
{
#ifdef TETERA_BROKEN
    double fx = x, fy = y;
#else
    double fx = x - 0.5, fy = y - 0.5;
#endif
    double ix = floor(fx), iy = floor(fy);
    float tx = (float)(fx - ix), ty = (float)(fy - iy);
    i64 c0 = clamp_index((i64)ix, (i64)w), c1 = clamp_index((i64)(ix + 1.0), (i64)w);
    i64 r0 = clamp_index((i64)iy, (i64)h), r1 = clamp_index((i64)(iy + 1.0), (i64)h);
    const float* a = plane + 3 * (r0 * (i64)w + c0);
    const float* b = plane + 3 * (r0 * (i64)w + c1);
    const float* c = plane + 3 * (r1 * (i64)w + c0);
    const float* d = plane + 3 * (r1 * (i64)w + c1);
    for (int k = 0; k < 3; k++) {
        float top = a[k] + tx * (b[k] - a[k]);
        float bottom = c[k] + tx * (d[k] - c[k]);
        out[k] = top + ty * (bottom - top);
    }
}

// The light each pixel of the padded frame lets through, averaged along its row's path
// through its exposure, from the grid the specimen drew wider: each sample where the pixel's
// middle looks, its column's and row's steps on the slide from the frame's corner, as far
// as the stage has moved.
extern "C" __global__ void field_path(float* through, const float* grid, const Path p)
{
    u32 col = thread_x(), row = thread_y();
    if (col >= p.width || row >= p.height) {
        return;
    }
    double i = (double)col, j = (double)row;
    double r = j - p.margin;
    float sum[3] = {0.0f, 0.0f, 0.0f};
    for (u32 s = 0; s < p.samples; s++) {
        double t = r * p.line_time + ((double)s + 0.5) / (double)p.samples * p.exposure;
        double dx = p.vx * t, dy = p.vy * t;
        float at[3];
        bilinear(grid, p.grid_width, p.grid_height,
                 (p.x + (i + 0.5) * p.ax + (j + 0.5) * p.bx + dx - p.ox) / p.q,
                 (p.y + (i + 0.5) * p.ay + (j + 0.5) * p.by + dy - p.oy) / p.q, at);
        for (int k = 0; k < 3; k++) {
            sum[k] += at[k];
        }
    }
    float* o = through + 3 * ((u64)row * p.width + col);
    for (int k = 0; k < 3; k++) {
        o[k] = sum[k] / (float)p.samples;
    }
}

// `optics.rs`'s `separable`, along the rows: each pixel the sum of `taps` weights times the
// pixels about it, held at the edges.
extern "C" __global__ void blur_gaussian_rows(float* out, const float* in, const float* weights,
                                              u32 taps, u32 w, u32 h)
{
    u32 col = thread_x(), row = thread_y();
    if (col >= w || row >= h) {
        return;
    }
    i64 r = (i64)(taps / 2u);
    float s0 = 0.0f, s1 = 0.0f, s2 = 0.0f;
    for (u32 k = 0; k < taps; k++) {
#ifdef TETERA_BROKEN
        i64 d = (i64)k - r + 1;
#else
        i64 d = (i64)k - r;
#endif
        i64 c = clamp_index((i64)col + d, (i64)w);
        const float* p = in + 3 * ((i64)row * (i64)w + c);
        float weight = weights[k];
        s0 += weight * p[0];
        s1 += weight * p[1];
        s2 += weight * p[2];
    }
    float* o = out + 3 * ((u64)row * w + col);
    o[0] = s0;
    o[1] = s1;
    o[2] = s2;
}

// `optics.rs`'s `separable`, down the columns.
extern "C" __global__ void blur_gaussian_columns(float* out, const float* in,
                                                 const float* weights, u32 taps, u32 w, u32 h)
{
    u32 col = thread_x(), row = thread_y();
    if (col >= w || row >= h) {
        return;
    }
    i64 r = (i64)(taps / 2u);
    float s0 = 0.0f, s1 = 0.0f, s2 = 0.0f;
    for (u32 k = 0; k < taps; k++) {
        i64 d = (i64)k - r;
        i64 rr = clamp_index((i64)row + d, (i64)h);
        const float* p = in + 3 * (rr * (i64)w + (i64)col);
        float weight = weights[k];
        s0 += weight * p[0];
        s1 += weight * p[1];
        s2 += weight * p[2];
    }
    float* o = out + 3 * ((u64)row * w + col);
    o[0] = s0;
    o[1] = s1;
    o[2] = s2;
}

// `optics.rs`'s `box_rows`: a running sum along `count` pixels `stride` floats apart from
// `from`, its window `radius` each way, each edge repeating its outermost pixel.
__device__ void box_line(float* out, const float* in, u64 from, u64 stride, u32 count,
                         u32 radius)
{
    float scale = 1.0f / (float)(2u * radius + 1u);
    u32 last = count - 1u;
#define AT(x) (in + from + stride * (u64)min((x), last))
    float sum[3];
    for (int c = 0; c < 3; c++) {
        // The window's right half first, as an f32 sum, then the first pixel's repeats.
        float right = -0.0f;
        for (u32 x = 1; x <= radius; x++) {
            right += AT(x)[c];
        }
#ifdef TETERA_BROKEN
        sum[c] = AT(0u)[c] * (float)radius + right;
#else
        sum[c] = AT(0u)[c] * (float)(radius + 1u) + right;
#endif
    }
    for (u32 x = 0; x < count; x++) {
        const float* entering = AT(x + radius + 1u);
        const float* leaving = AT(x >= radius ? x - radius : 0u);
        float* o = out + from + stride * (u64)x;
        for (int c = 0; c < 3; c++) {
            o[c] = sum[c] * scale;
            sum[c] += entering[c] - leaving[c];
        }
    }
#undef AT
}

// A box blur of `radius` along each row: a thread a row.
extern "C" __global__ void blur_box_rows(float* out, const float* in, u32 w, u32 h, u32 radius)
{
    u32 row = thread_x();
    if (row >= h) {
        return;
    }
    box_line(out, in, 3 * (u64)row * w, 3, w, radius);
}

// A box blur of `radius` down each column, as the CPU's along the rows of the plane turned
// about its diagonal: a thread a column.
extern "C" __global__ void blur_box_columns(float* out, const float* in, u32 w, u32 h,
                                            u32 radius)
{
    u32 col = thread_x();
    if (col >= w) {
        return;
    }
    box_line(out, in, 3 * (u64)col, 3 * (u64)w, h, radius);
}

// `levels.rs`'s `weight`: a level's hat at a pixel `height` µm high.
__device__ __forceinline__ float level_weight(float height, const Density* d)
{
#ifdef TETERA_BROKEN
    float t = height - d->level;
#else
    float t = (height - d->level) * d->inv_step;
#endif
    if ((t < 0.0f && d->lowest != 0u) || (t > 0.0f && d->highest != 0u)) {
        t = 0.0f;
    }
    return fmaxf(1.0f - fabsf(t), 0.0f);
}

// Each frame pixel's optical density, `od`, plus its share of the blurred plane's: the
// plane's pixel inside its margin, as a density, weighed by the level at the pixel's height.
extern "C" __global__ void field_density(float* od, const float* blurred, const float* heights,
                                         const Density d)
{
    u32 col = thread_x(), row = thread_y();
    if (col >= d.width || row >= d.height) {
        return;
    }
    u64 k = (u64)row * d.width + col;
    u64 from = (u64)(row + d.margin) * d.padded + d.margin;
    const float* b = blurred + 3 * (from + col);
    float weight = d.weighted != 0u ? level_weight(heights[k], &d) : 1.0f;
    if (weight > 0.0f) {
        float* t = od + 3 * k;
        for (int c = 0; c < 3; c++) {
            t[c] += weight * -log10f(fmaxf(b[c], MIN_POSITIVE_F));
        }
    }
}

// `dust::shade`: the share of the light the specks on the optics let through at the site
// (`x`, `y`), each a Gaussian shadow.
__device__ float shade(const Light* l, float x, float y)
{
    float through = 1.0f;
    for (u32 s = 0; s < l->specks; s++) {
        const float* d = l->speck + 4 * s;
#ifdef TETERA_BROKEN
        float r = 2.0f * d[2];
#else
        float r = d[2];
#endif
        float dx = (x - d[0]) / r;
        float dy = (y - d[1]) / r;
        through *= 1.0f - d[3] * expf(-0.5f * (dx * dx + dy * dy));
    }
    return through;
}

// Each frame pixel's irradiance through its optical density, in place: `Light::at` at the
// pixel's place on the whole sensor, `Framing::place`, in the shadow of the dust on the
// optics there.
extern "C" __global__ void field_light(float* rgb, const Light l)
{
    u32 col = thread_x(), row = thread_y();
    if (col >= l.width || row >= l.height) {
        return;
    }
    float u = (float)((l.first_x + ((double)col + 0.5) * l.binning) / l.sensor_w * 2.0 - 1.0);
    float v = (float)((l.first_y + ((double)row + 0.5) * l.binning) / l.sensor_h * 2.0 - 1.0);
#ifdef TETERA_BROKEN
    float uneven = 1.0f + l.unevenness * (0.6f * u - 0.3f * v - 0.1f * u * v);
#else
    float uneven = 1.0f + l.unevenness * (0.6f * u - 0.3f * v + 0.1f * u * v);
#endif
    float vignette = 1.0f - l.vignetting * (u * u + v * v) / 2.0f;
    float k = l.intensity * uneven * vignette;
    if (l.specks > 0u) {
        float x = (float)(l.first_x + ((double)col + 0.5) * l.binning);
        float y = (float)(l.first_y + ((double)row + 0.5) * l.binning);
        k = k * shade(&l, x, y);
    }
    float* p = rgb + 3 * ((u64)row * l.width + col);
    for (int c = 0; c < 3; c++) {
        p[c] = k * l.warmth[c] * powf(10.0f, -p[c]);
    }
}
