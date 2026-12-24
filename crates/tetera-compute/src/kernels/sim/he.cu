// The H&E sample on the GPU (P1.22): tetera-sim-sample's `he` and `render` modules, the CPU
// twin, in the same order of operations. Ported from Tetera's `he.cu`; the stain's factors,
// the patch's pixels placed by their indices on its level, and transmittance as each pixel's
// result are P1.02's.
//
// Two passes, as the CPU's: `he_nuclei` and `he_red_cells` decide each grid cell's nucleus or
// red cell at its own centre; `he_render` then makes each pixel on its own, from its column
// and the cells around it, in a fixed order, so that no thread changes another's result.
//
// TETERA_BROKEN, for the twin tests alone: each pixel's points sit at their squares' corners,
// not their middles.

#include "sim.cuh"

// Salts, as `he.rs` numbers them.
#define MASK 1u
#define GLANDS 10u
#define FAT 11u
#define ANGLE 12u
#define WAVER 13u
#define CLEFT 14u
#define GLAND_CELLS 15u
#define GLAND_EDGE 16u
#define FAT_CELLS 17u
#define VESSELS 18u
#define NUCLEI 20u
#define NUCLEUS_EDGE 21u
#define CHROMATIN 22u
#define RED_CELLS 23u
#define FOLDS 24u
#define OUTLINE 25u

#define EDGE_UM 120.0
#define EDGE_WAVELENGTH 700.0
#define NUCLEUS_CELL 10.0
#define RED_CELL_CELL 7.0
#define RED_CELL_RADIUS 3.6f
#define FIBRE_CELL 40.0
#define LAYER 0.5f

// The section and its stain, as `kernels::sim::HeSection` packs it: its pieces, each its
// middle's x and y and its half-widths, µm; its seed, folded; and the stain's factors.
struct Section {
    double pieces[16];
    u32 seed;
    u32 piece_count;
    u32 folds;
    float thickness;
    float stain_h;
    float stain_e;
    float stain_n;
    u32 pad;
};

// A grid of cells, as the CPU's `Cells`: its first cell and how many across and down.
struct Grid {
    int i0, j0, columns, rows;
};

// The pixels to draw: from `first` on a level of `pixel` µm, `points` a side each, summed
// over the whole section or from `from` to `to` µm above its lower face.
struct Tile {
    double pixel;
    i64 first_x, first_y;
    u32 width, height, points, whole;
    float from, to;
};

// A cell's nucleus: its centre, and its depth, axes, orientation and darkness; `present` 0
// where the cell has none.
struct Nucleus {
    double cx, cy;
    float depth, a, b, c, angle, darkness;
    u32 present, pad;
};

// A cell's red cell: its centre and depth; `present` 0 where the cell has none.
struct RedCell {
    double cx, cy;
    float depth;
    u32 present;
};

// Haematoxylin's and eosin's optical density per unit amount, in red, green and blue.
__constant__ float HAEMATOXYLIN[3] = {0.650f, 0.704f, 0.286f};
__constant__ float EOSIN[3] = {0.072f, 0.990f, 0.105f};

// --- he.rs ---

struct Column {
    float h, e, nuclei, vessel, angle;
};

__device__ float within_piece(u32 seed, const double* p, double x, double y)
{
    double u = (x - p[0]) / p[2], v = (y - p[1]) / p[3];
    double d = (sqrt(u * u + v * v) - 1.0) * fmin(p[2], p[3]);
    float noise = improved(seed, OUTLINE, x, y, EDGE_WAVELENGTH);
    // f32::clamp(-1, 1), a NaN kept.
    if (noise < -1.0f) {
        noise = -1.0f;
    }
    if (noise > 1.0f) {
        noise = 1.0f;
    }
    double rough = EDGE_UM * (double)noise;
    return 1.0f - smoothstep_f(-2.0f, 2.0f, (float)(d + rough));
}

// `Pieces::within`: the most of any piece; 1 with none.
__device__ float within_pieces(const Section* s, double x, double y)
{
    if (s->piece_count == 0u) {
        return 1.0f;
    }
    float most = 0.0f;
    for (u32 k = 0; k < s->piece_count; k++) {
        most = fmaxf(most, within_piece(s->seed, s->pieces + 4 * k, x, y));
    }
    return most;
}

__device__ float tissue_at(const Section* s, double x, double y)
{
    float within = within_pieces(s, x, y);
    if (within == 0.0f) {
        return 0.0f;
    }
    return within * smoothstep_f(-0.152f, -0.148f, fbm(s->seed, MASK, x, y, 800.0, 4u));
}

__device__ float thickness_at(const Section* s, double x, double y)
{
    bool folded = s->folds != 0u && fabsf(improved(s->seed, FOLDS, x, y, 2000.0)) < 0.03f;
    return folded ? 2.0f * s->thickness : s->thickness;
}

__device__ float fibre_angle(u32 seed, double x, double y)
{
    return PI_F * improved(seed, ANGLE, x, y, 250.0);
}

// One corner's stripes, in its direction and its own coordinates.
__device__ float stripe(u32 seed, double x, double y, double cx, double cy, double kx, double ky,
                        float waver)
{
    double ox = (cx + kx) * FIBRE_CELL, oy = (cy + ky) * FIBRE_CELL;
    float theta = fibre_angle(seed, ox, oy);
    float dx = (float)(x - ox), dy = (float)(y - oy);
    float across = -sinf(theta) * dx + cosf(theta) * dy;
    float bundle = 0.5f + 0.5f * sinf(TAU_F * across / 6.0f + waver);
    float fibril = 0.5f + 0.5f * sinf(TAU_F * across / 1.7f + 2.0f * waver);
    float s = 0.65f * bundle + 0.35f * fibril;
    return s * s * s;
}

__device__ float collagen(u32 seed, double x, double y)
{
    double fx = x / FIBRE_CELL, fy = y / FIBRE_CELL;
    double cx = floor(fx), cy = floor(fy);
    float tx = (float)(fx - cx), ty = (float)(fy - cy);
    float waver = 2.5f * improved(seed, WAVER, x, y, 30.0);
    float top = stripe(seed, x, y, cx, cy, 0.0, 0.0, waver) * (1.0f - tx)
        + stripe(seed, x, y, cx, cy, 1.0, 0.0, waver) * tx;
    float bottom = stripe(seed, x, y, cx, cy, 0.0, 1.0, waver) * (1.0f - tx)
        + stripe(seed, x, y, cx, cy, 1.0, 1.0, waver) * tx;
    float f = top * (1.0f - ty) + bottom * ty;
    float cleft = smoothstep_f(-0.44f, -0.46f, improved(seed, CLEFT, x, y, 40.0));
    float grain = 0.85f + 0.15f * improved(seed, WAVER + 100u, x, y, 0.8);
    return 0.16f * (0.45f + 0.55f * f) * grain * (1.0f - cleft);
}

// `HeSample::column`, the stain's factors last.
__device__ Column column(const Section* s, double x, double y)
{
    Column out;
    out.h = 0.0f;
    out.e = 0.0f;
    out.nuclei = 0.0f;
    out.vessel = 0.0f;
    out.angle = 0.0f;
    u32 seed = s->seed;
    float tissue = tissue_at(s, x, y);
    if (tissue == 0.0f) {
        return out;
    }
    float glands = smoothstep_f(0.175f, 0.225f, improved(seed, GLANDS, x, y, 450.0));
    float fat = smoothstep_f(0.275f, 0.325f, improved(seed, FAT, x, y, 350.0)) * (1.0f - glands);
    float stroma = 1.0f - glands - fat;
    float h = 0.0f, e = 0.0f, epithelium = 0.0f;
    float angle = fibre_angle(seed, x, y);
    if (glands > 0.0f) {
        Cellular g = cellular(seed, GLAND_CELLS, x, y, 180.0);
        float radius = 180.0f * (0.30f + 0.12f * unit_f(g.hash));
        float d = g.f1 * (1.0f + 0.06f * improved(seed, GLAND_EDGE, x, y, 25.0));
        float lumen = 1.0f - smoothstep_f(radius - 17.0f, radius - 15.0f, d);
        float epi = smoothstep_f(radius - 17.0f, radius - 15.0f, d)
            * (1.0f - smoothstep_f(radius - 1.0f, radius + 1.0f, d));
        epithelium = glands * epi;
        stroma += glands * (1.0f - lumen - epi);
        h = h + 0.02f * epithelium;
        e = e + 0.10f * epithelium;
        if (epi > 0.0f) {
            // Columnar cells: nuclei along the radius.
            angle = atan2f(g.oy, g.ox);
        }
    }
    // Vessels run through stroma and fat.
    float v = fabsf(improved(seed, VESSELS, x, y, 350.0));
    float vessel = (1.0f - smoothstep_f(0.022f, 0.028f, v)) * (1.0f - glands);
    float wall = smoothstep_f(0.022f, 0.028f, v) * (1.0f - smoothstep_f(0.030f, 0.034f, v))
        * (1.0f - glands);
    float open = fmaxf(1.0f - vessel - wall, 0.0f);
    if (stroma > 0.0f) {
        float k = stroma * open;
        h = h + 0.0f * k;
        e = e + collagen(seed, x, y) * k;
    }
    if (fat > 0.0f) {
        Cellular c = cellular(seed, FAT_CELLS, x, y, 70.0);
        float membrane = 1.0f - smoothstep_f(0.9f, 1.5f, c.f2 - c.f1);
        e += 0.12f * membrane * fat * open;
    }
    e += 0.16f * wall;
    float nuclei = (0.30f * stroma + 0.85f * epithelium + 0.06f * fat) * open;
    out.h = h * tissue * s->stain_h;
    out.e = e * tissue * s->stain_e;
    out.nuclei = fminf(nuclei * tissue * s->stain_n, 1.0f);
    out.vessel = vessel * tissue;
    out.angle = angle;
    return out;
}

// `HeSample::nucleus`, for each cell of the grid `g`.
extern "C" __global__ void he_nuclei(Nucleus* out, const Section s, const Grid g)
{
    u32 k = blockIdx.x * blockDim.x + threadIdx.x;
    if (k >= (u32)g.columns * (u32)g.rows) {
        return;
    }
    int i = g.i0 + (int)(k % (u32)g.columns), j = g.j0 + (int)(k / (u32)g.columns);
    u32 h = hash3(s.seed, NUCLEI, i, j, 0);
    float u[7];
    for (u32 q = 0; q < 7u; q++) {
        u[q] = unit_f(hash3(s.seed, NUCLEI + 100u + q, i, j, 0));
    }
    Nucleus n;
    n.cx = ((double)i + 0.5 + 0.35 * (double)(2.0f * u[0] - 1.0f)) * NUCLEUS_CELL;
    n.cy = ((double)j + 0.5 + 0.35 * (double)(2.0f * u[1] - 1.0f)) * NUCLEUS_CELL;
    n.depth = 0.0f;
    n.a = 0.0f;
    n.b = 0.0f;
    n.c = 0.0f;
    n.angle = 0.0f;
    n.darkness = 0.0f;
    n.present = 0u;
    n.pad = 0u;
    Column col = column(&s, n.cx, n.cy);
    if (!(unit_f(h) >= col.nuclei)) {
        float a = 2.2f + 1.6f * u[2];
        n.depth = thickness_at(&s, n.cx, n.cy) * u[3];
        n.a = a;
        n.b = a * (0.55f + 0.45f * u[4]);
        n.c = 2.0f + u[5];
        n.angle = col.angle;
        n.darkness = 0.50f * (0.8f + 0.4f * u[6]) * s.stain_h;
        n.present = 1u;
    }
    out[k] = n;
}

// `HeSample::red_cell`, for each cell of the grid `g`.
extern "C" __global__ void he_red_cells(RedCell* out, const Section s, const Grid g)
{
    u32 k = blockIdx.x * blockDim.x + threadIdx.x;
    if (k >= (u32)g.columns * (u32)g.rows) {
        return;
    }
    int i = g.i0 + (int)(k % (u32)g.columns), j = g.j0 + (int)(k / (u32)g.columns);
    float u[4];
    for (u32 q = 0; q < 4u; q++) {
        u[q] = unit_f(hash3(s.seed, RED_CELLS + q, i, j, 0));
    }
    RedCell r;
    r.cx = ((double)i + 0.5 + 0.25 * (double)(2.0f * u[1] - 1.0f)) * RED_CELL_CELL;
    r.cy = ((double)j + 0.5 + 0.25 * (double)(2.0f * u[2] - 1.0f)) * RED_CELL_CELL;
    r.depth = 0.0f;
    r.present = 0u;
    if (!(u[0] >= 0.7f * column(&s, r.cx, r.cy).vessel)) {
        float t = thickness_at(&s, r.cx, r.cy);
        r.depth = 1.0f + (t - 2.0f) * u[3];
        r.present = 1u;
    }
    out[k] = r;
}

// `HeSample::nucleus_density`.
__device__ float nucleus_density(u32 seed, const Nucleus* n, double x, double y, float depth)
{
    float dx = (float)(x - n->cx), dy = (float)(y - n->cy);
    float sn = sinf(n->angle), cs = cosf(n->angle);
    float along = cs * dx + sn * dy, across = -sn * dx + cs * dy;
    float dz = depth - n->depth;
    float la = along / n->a, lb = across / n->b, lc = dz / n->c;
    float lateral = la * la + lb * lb;
    float q = lateral + lc * lc;
    if (q > 1.2f) {
        return 0.0f;
    }
    float edge = q * (1.0f + 0.08f * improved(seed, NUCLEUS_EDGE, x, y, 2.0));
    float body = smoothstep_f(1.0f, 0.82f, edge) * (1.0f - 0.25f * q);
    float cross_section = fmaxf(1.0f - lc * lc, 1e-3f);
    float rim = 1.0f + 0.3f * smoothstep_f(0.6f, 0.85f, lateral / cross_section);
    float clumps = 1.0f - smoothstep_f(0.0f, 0.35f, cellular(seed, CHROMATIN, x, y, 0.7).f1);
    float grain = improved(seed, CHROMATIN + 100u, x, y, 0.5);
    float chromatin = 0.62f + 0.25f * clumps + 0.13f * grain;
    return n->darkness * body * rim * chromatin;
}

// `HeSample::red_cell_density`.
__device__ float red_cell_density(const Section* s, const RedCell* c, double x, double y,
                                  float depth)
{
    float dx = (float)(x - c->cx), dy = (float)(y - c->cy);
    float r = sqrtf(dx * dx + dy * dy) / RED_CELL_RADIUS;
    if (r > 1.0f) {
        return 0.0f;
    }
    float disc = smoothstep_f(1.0f, 0.9f, r) * smoothstep_f(1.0f, 0.8f, fabsf(depth - c->depth));
    return 0.40f * (1.0f - 0.35f * (1.0f - r * r)) * disc * s->stain_e;
}

// The cell of `g` that holds (x, y) moved by (di, dj), if the grid has it: it always does
// for a point of the region the grid was made for.
__device__ __forceinline__ int cell_at(const Grid* g, double cell, double x, double y, int di,
                                       int dj)
{
    int c = (int)floor(x / cell) + di - g->i0, r = (int)floor(y / cell) + dj - g->j0;
    if (c < 0 || r < 0 || c >= g->columns || r >= g->rows) {
        return -1;
    }
    return r * g->columns + c;
}

// --- render.rs ---

// `render::point`: the stains at (x, y), summed over the tile's depths.
__device__ void point(const Section* s, const Tile* t, const Nucleus* nuclei, const Grid* ng,
                      const RedCell* red, const Grid* rg, double x, double y, float* out_h,
                      float* out_e)
{
    Column c = column(s, x, y);
    float thickness = thickness_at(s, x, y);
    float from, to;
    if (t->whole) {
        from = 0.0f;
        to = thickness;
    } else {
        from = fmaxf(t->from, 0.0f);
        to = fminf(t->to, thickness);
    }
    float sum_h = 0.0f, sum_e = 0.0f;
    if (c.h == 0.0f && c.e == 0.0f && c.nuclei == 0.0f && c.vessel == 0.0f) {
        *out_h = sum_h;
        *out_e = sum_e;
        return;
    }
    for (float z = from; z < to; z += LAYER) {
        float layer = fminf(LAYER, to - z);
        float mid = z + layer / 2.0f;
        float nucleus = 0.0f, red_cell = 0.0f;
        for (int dj = -1; dj <= 1; dj++) {
            for (int di = -1; di <= 1; di++) {
                int nk = cell_at(ng, NUCLEUS_CELL, x, y, di, dj);
                if (nk >= 0 && nuclei[nk].present != 0u) {
                    nucleus = fmaxf(nucleus, nucleus_density(s->seed, nuclei + nk, x, y, mid));
                }
            }
        }
        for (int dj = -1; dj <= 1; dj++) {
            for (int di = -1; di <= 1; di++) {
                int rk = cell_at(rg, RED_CELL_CELL, x, y, di, dj);
                if (rk >= 0 && red[rk].present != 0u) {
                    red_cell = fmaxf(red_cell, red_cell_density(s, red + rk, x, y, mid));
                }
            }
        }
        sum_h += (c.h + nucleus) * layer;
        sum_e += (c.e + red_cell) * layer;
    }
    *out_h = sum_h;
    *out_e = sum_e;
}

// `render::draw`, then `he::transmittance`: each pixel's stains averaged over its points, as
// the light it lets through in red, green and blue, three floats a pixel, row by row.
extern "C" __global__ void he_render(float* out, const Nucleus* nuclei, const RedCell* red,
                                     const Section s, const Tile t, const Grid ng, const Grid rg)
{
    u32 col = thread_x(), row = thread_y();
    if (col >= t.width || row >= t.height) {
        return;
    }
    u32 points = t.points;
    float weight = 1.0f / (float)(points * points);
    double i = (double)(t.first_x + (i64)col);
    double j = (double)(t.first_y + (i64)row);
    float sum_h = 0.0f, sum_e = 0.0f;
    for (u32 k = 0; k < points * points; k++) {
#ifdef TETERA_BROKEN
        double ox = (double)(k % points), oy = (double)(k / points);
#else
        double ox = (double)(k % points) + 0.5, oy = (double)(k / points) + 0.5;
#endif
        // The level's corner, (0, 0), is the origin: added, as the CPU adds it.
        double x = 0.0 + (i + ox / (double)points) * t.pixel;
        double y = 0.0 + (j + oy / (double)points) * t.pixel;
        float h, e;
        point(&s, &t, nuclei, &ng, red, &rg, x, y, &h, &e);
        sum_h += h * weight;
        sum_e += e * weight;
    }
    float* o = out + 3 * ((u64)row * t.width + col);
    for (int c = 0; c < 3; c++) {
        float od = sum_h * HAEMATOXYLIN[c] + sum_e * EOSIN[c];
        o[c] = powf(10.0f, -od);
    }
}
