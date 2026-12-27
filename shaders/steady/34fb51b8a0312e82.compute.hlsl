// SPDX-License-Identifier: GPL-3.0-or-later
// In place of the translation of 34fb51b8a0312e82 while `steady_light` (`LARP_STEADY_LIGHT`) is on.
// From Beer 0.15.5 (Beer-XOF, GPL-3.0-or-later; its shaders/opt-in/34fb51b8a0312e82.compute.hlsl), names changed only.
// The program with the hold: the matte, the glossy and the translucent indirect light keep a long memory on like
// surfaces, at rest and on a surface the view moves over. Beside something that moves by itself 4 frames are kept.
//
// 34fb51b8a0312e82, compute: Temporal GI reprojection & accumulation (diffuse, specular, translucent, half-res RGB565).
// Runs every frame in 23/24 windows (0.207 ms avg / 0.318 ms max).
//
// Interface (matches translation 1:1):
// - b0, space0: UserData (8 dwords): ud[1].x = tab0, ud[1].y = tab1
// - t252, space1: descriptor table slot lists
// - t253, space1: per-slot raw buffer view byte shifts
// - s0, s1, space0: immediate static samplers
// - ResourceDescriptorHeap: CBVs, raw SRVs, Texture2D<float4>, RWTexture2D<float4> via tab0 / tab1
//
// Optimizations vs translated DXIL (2,110 IR insts, 83 raw loads, 155 selects, 98 branches):
// - Native [WaveSize(32)] [numthreads(8, 4, 1)] (1 exact Ampere wave per thread group).
// - Coalesces tab1 descriptor table fetches into Load3/Load4 batches (28 scalar loads -> 9).
// - Vectorizes all 4 bilateral reprojection taps into branchless float4 SIMD + single uniform normal check.
// - Skips 5 history/AO texture gathers + HDR blend when disoccluded (wSum <= 0).
// - Replaces branchy gather/shift/surface-class logic with branchless select+dot4.
// - Eliminates redundant CBV/raw/texture re-loads (cbMain+32 4x->1x, cbMain+256 5x->1x,
//   prevExp 3x->1x, cbTonemap+672 3x->1x, expLut/cbTonemap+144 2x->1x).
// - Unifies early-clear path and lazily skips view-ray alignment math unless specular/translucent blends.

cbuffer UserData : register(b0, space0)
{
    uint4 ud[2];
};

ByteAddressBuffer t_tables : register(t252, space1);
ByteAddressBuffer t_shifts : register(t253, space1);

SamplerState s0 : register(s0, space0);
SamplerState s1 : register(s1, space0);

// The heap's layout per compiled variant (the build gives LARP_VIEW_HEAP_SIZE): the
// same formula as `descriptor::host::title_end`.
#include "view_heap_layout.hlsli"
static const uint NULL_VIEW_SLOT = NULL_SLOT;
static const uint SHIFT_MAX_SLOT = 2097151u;
static const uint RAW_MAX_OFFSET = 2147483584u;

// Frames of history kept wherever the reprojection holds (0: the title's own rule alone).
#ifndef STEADY_FRAMES
#define STEADY_FRAMES 8
#endif

static const float3 LUMA_WEIGHTS = float3(0.212500006f, 0.715399981f, 0.0720999986f);

uint table_word_at(uint table_dw_base, uint entry_byte_off)
{
    return t_tables.Load(table_dw_base + (entry_byte_off >> 3u));
}

ByteAddressBuffer open_cbv_word(uint w, out uint base_off)
{
    bool hi = (w >> 31u) != 0u;
    base_off = select(hi, w << 4u, 0u);
    uint slot = min(select(hi, HEAP_VIEW_SLOT, w), NULL_VIEW_SLOT);
    ByteAddressBuffer buf = ResourceDescriptorHeap[slot];
    return buf;
}

ByteAddressBuffer open_raw_word(uint w, out uint base_off)
{
    bool hi = (w >> 31u) != 0u;
    uint sh = t_shifts.Load(min(w, SHIFT_MAX_SLOT) << 2u);
    base_off = select(hi, w << 4u, sh);
    uint slot = min(select(hi, HEAP_VIEW_SLOT, w), NULL_VIEW_SLOT);
    ByteAddressBuffer buf = ResourceDescriptorHeap[slot];
    return buf;
}

uint raw_off(uint base_off, uint off)
{
    uint sum = base_off + off;
    return min(select(sum < base_off, off, sum), RAW_MAX_OFFSET);
}

float3 decode_oct(float2 e)
{
    float nz = 1.0f - abs(e.x) - abs(e.y);
    float t  = saturate(-nz);
    float2 xy = e + select(e >= 0.0f, -t, t);
    return normalize(float3(xy, nz));
}

float2 encode_oct_unorm(float3 n)
{
    float invL1 = 1.0f / (abs(n.x) + abs(n.y) + abs(n.z));
    float2 oct = n.xy * invL1;
    float negZ = saturate(-n.z * invL1);
    oct += select(oct >= 0.0f, negZ, -negZ);
    return oct * 0.5f + 0.5f;
}

uint pack_rgb9e5(float3 rgb)
{
    float3 c = min(max(rgb, 0.0f), 65408.0f);
    float maxC = max(1.52587891e-05f, max(c.x, max(c.y, c.z)));
    uint e = (asuint(maxC) + 125845504u) & 2139095040u;
    float bias = asfloat(e);
    uint r = asuint(bias + c.x) & 511u;
    uint g = asuint(bias + c.y);
    uint b = asuint(bias + c.z);
    return ((e << 4u) + 268435456u) | (b << 18u) | (g << 9u) | r;
}

// HOLD_ROUND: a threshold in [0, 1) that differs from pixel to pixel and from frame to frame: by the new light's own
// digits and by the pixel's depth. Where the new light is exactly nothing in many frames its digits do not change, and
// one pixel would get one threshold every time; the depth changes with the jitter on every surface that does not face
// the camera squarely, and comes round again with it (after 32 frames with Ray Reconstruction, 18 without at DLSS
// Quality, 16 at DLAA), so such a pixel gets that many thresholds in turn.
float hold_dice(uint2 p, float3 seed, float z)
{
    uint3 s = asuint(seed);
    uint h = (p.x * 2654435761u) ^ (p.y * 2246822519u) ^ (s.x * 3266489917u) ^ (s.y * 668265263u) ^ (s.z * 374761393u);
    h ^= asuint(z) * 2869860233u;
    h ^= h >> 15u;
    h *= 739982445u;
    h ^= h >> 12u;
    h *= 695872825u;
    h ^= h >> 15u;
    return (float)(h >> 8u) * 5.96046448e-08f;
}

// HOLD_ROUND: pack_rgb9e5 that rounds up or down by the remainder against the threshold u instead of to the nearest
// step, so the mean over the frames is the unrounded value (a step is the 512th of the brightest colour's power of
// two; the largest value stays at 511 steps).
uint pack_rgb9e5_dice(float3 rgb, float u)
{
    float3 c = min(max(rgb, 0.0f), 65408.0f);
    float maxC = max(1.52587891e-05f, max(c.x, max(c.y, c.z)));
    uint e = (asuint(maxC) + 125845504u) & 2139095040u;
    float bias = asfloat(e);
    float step = bias * 1.1920929e-07f;
    c = clamp(mad(u - 0.5f, step, c), 0.0f, 511.25f * step);
    uint r = asuint(bias + c.x) & 511u;
    uint g = asuint(bias + c.y);
    uint b = asuint(bias + c.z);
    return ((e << 4u) + 268435456u) | (b << 18u) | (g << 9u) | r;
}

// HOLD_ROUND: a colour on the grid of the 11/11/10-bit picture (six, six and five digits under the leading one),
// rounded up or down by the remainder against the threshold u. The picture's own conversion cuts off downward; a
// value on its grid passes unchanged.
float3 hold_round_copy(float3 c, float u)
{
    float3 v = max(c, 0.0f);
    float3 ulp = asfloat(asuint(v) & 2139095040u) * float3(0.015625f, 0.015625f, 0.03125f);
    ulp = max(ulp, float3(9.53674316e-07f, 9.53674316e-07f, 1.90734863e-06f));
    return floor(v / ulp + u) * ulp;
}

float3 tonemap_fwd(float3 c, float s)
{
    return c / mad(s, dot(c, LUMA_WEIGHTS), 1.0f);
}

float3 tonemap_inv(float3 c, float s)
{
    return c / mad(-dot(c, LUMA_WEIGHTS), s, 1.0f);
}

float3 weighted_gather_rgb(float4 w, float4 gR, float4 gG, float4 gB)
{
    bool4 pos = (w > 0.0f);
    return float3(
        dot(select(pos, gR, 0.0f), w),
        dot(select(pos, gG, 0.0f), w),
        dot(select(pos, gB, 0.0f), w));
}

#if STEADY_FRAMES > 0
// History length up to which a pixel's gather is averaged with its neighbours' (below).
#ifndef STEADY_FILL
#define STEADY_FILL 3
#endif
// The floor where the surface itself moves (motionFactor 1: a car's own pixels, not the road under a
// moving view, whose motion is the view's), and the motion below which the search runs.
#ifndef STEADY_MOVING
#define STEADY_MOVING 2
#endif
#ifndef STEADY_STILL
#define STEADY_STILL 0.5f
#endif
// What the rules below take for the surface's own motion. `motionFactor` is 1 from a thousandth of the screen a
// frame: 1.9 pixels across and 1.1 down at 1920x1080, and the rules shut at half of that. A leaf's motion carries
// its sway (the title's leaf programs work the wind out a second time, for the last frame), so a leaf in the wind
// was a moving surface like a car: no search, never the far-leaf rule, two frames of floor, and its light is one
// sample of a grainy gather again.
// So a pixel with the leaf mark is judged by its sway in thousandths of the screen's height per frame,
// the same across and down and at every render size, 1 at LEAF_SWAY (`steadyMotion`, where motionFactor is made):
// the rules stay open up to half of it and the floor falls over the whole of it. The history is fetched where the
// leaf's own motion puts it, and the tests of class, depth and normal and both clips hold as before. Every other
// surface and the title's own tests keep motionFactor. Too high a limit shows as light that lags on a frond swinging
// across the edge of a lamp's light, for the floor's frames (the far-leaf rule's guard gives its longer history up
// in four).
//
// 6 keeps the rules open up to 3.2 pixels a frame at 1080 rows (2.9 at 960, 4.3 at 1440). Measured standing still at
// night (block matching over eight frames of a bug report, 20 to 30 ms apart), nine in ten leaf blocks of a near tree
// swayed under 1.8 pixels a frame at 1080 rows: that passes with room for frames 33 ms apart. Seen in play: less
// boiling light on leaves.
#ifndef LEAF_SWAY
#define LEAF_SWAY 6.0f
#endif
#define STEADY_MOTION steadyMotion
// How far the floor's history may lie from this frame's light around the pixel before the title's own
// length is used there: STEADY_CLIP standard errors of the like pixels' mean (their spread over the
// root of their number: the mean of nine gathers is three times surer than one gather, and a range of
// whole spreads let a car's old shade through wherever the grain was strong), plus STEADY_CLIP_REL of
// that mean, in the blend's compressed space. And the like pixels the test needs: with fewer (thin cover such
// as foliage) the floor holds as before.
#ifndef STEADY_CLIP
#define STEADY_CLIP 2.5f
#endif
#ifndef STEADY_CLIP_REL
#define STEADY_CLIP_REL 0.1f
#endif
#ifndef STEADY_CLIP_MIN
#define STEADY_CLIP_MIN 5.0f
#endif

uint steady_class(uint m)
{
    uint id3 = m & 7u;
    return select((m & 3u) == 1u, 1u, select(id3 == 2u, 2u, select((id3 == 3u) | ((m & 64u) != 0u), 3u, 0u)));
}

// The blend's compressed space (one bright sample does not spread) and back.
float3 steady_comp(float3 c)
{
    return select(c > 1.0f, sqrt(c), c);
}

float3 steady_expand(float3 m)
{
    return select(m > 1.0f, m * m, m);
}

// The gather at `at` and eight neighbours two pixels apart (a 5 x 5 footprint), each taken only
// where it is the same class of surface at a like depth, in the compressed space: their mean, their
// spread (standard deviation) and how many were taken (the centre always is).
void steady_moments(Texture2D<float4> diffTex, Texture2D<float4> zTex, Texture2D<float4> matTex,
                    int2 at, int2 last, float3 centre, float z, float2 zParams, uint cls, float scale,
                    out float3 mean, out float3 spread, out float n)
{
    static const int2 OFFS[8] = {
        int2(-2, -2), int2(0, -2), int2(2, -2), int2(-2, 0),
        int2(2, 0),   int2(-2, 2), int2(0, 2),  int2(2, 2)
    };
    float3 c0 = steady_comp(centre);
    float3 sum = c0;
    float3 sq = c0 * c0;
    n = 1.0f;
    float  invZ = 1.0f / max(9.99999975e-06f, z);
    [unroll]
    for (uint i = 0u; i < 8u; i++)
    {
        int3  p = int3(clamp(at + OFFS[i], int2(0, 0), last), 0);
        float d = zTex.Load(p).x;
        float nz = zParams.x / ((zParams.y + 1.0f) - d);
        bool  ok = (d != 0.0f) & (abs(nz - z) * invZ < 0.0500000007f) &
                   (steady_class(asuint(matTex.Load(p).y)) == cls);
        float3 c = steady_comp(diffTex.Load(p).xyz * scale);
        sum += select(ok, c, 0.0f);
        sq += select(ok, c * c, 0.0f);
        n += select(ok, 1.0f, 0.0f);
    }
    mean = sum / n;
    spread = sqrt(max(sq / n - mean * mean, 0.0f));
}

// The gather at `at` averaged with its like neighbours (steady_moments). For pixels with next to no
// history, such as ground a vehicle has just uncovered: there the title's rule shows one sample.
float3 steady_fill(Texture2D<float4> diffTex, Texture2D<float4> zTex, Texture2D<float4> matTex,
                   int2 at, int2 last, float3 centre, float z, float2 zParams, uint cls, float scale)
{
    float3 mean;
    float3 spread;
    float  n;
    steady_moments(diffTex, zTex, matTex, at, last, centre, z, zParams, cls, scale, mean, spread, n);
    return steady_expand(mean);
}

// With none of the reprojection's four taps on this pixel's surface, the last frame's pixels around
// them are looked through for it: six by six, each put to the taps' own three tests (class of
// surface, depth, normal), and of those that pass the one taken that is nearest and has the most
// frames of history. Thin cover whose normal at one pixel turns from frame to frame, foliage above
// all, fails the normal test at its own pixel every frame or two while a like leaf is a pixel or two
// away. Left to the title's rule such a pixel starts over from one sample of the gather each time,
// and that sample is dark at most pixels and very bright at a few: lit foliage pulses.
bool steady_search(Texture2D<float4> zTex, Texture2D<float4> nTex, Texture2D<float4> mTex,
                   int2 base, float2 at, int2 last, float z, float3 N, uint cls,
                   float depthScale, float depthBias,
                   out int2 found, out float foundRelDz, out float foundNdot, out uint foundMeta)
{
    found = base;
    foundRelDz = 0.0f;
    foundNdot = 0.0f;
    foundMeta = 0u;
    float best = 0.0f;
    float invZ = 1.0f / max(9.99999975e-06f, z);
    [loop]
    for (int oy = -2; oy <= 3; oy++)
    {
        [loop]
        for (int ox = -2; ox <= 3; ox++)
        {
            int2 p = base + int2(ox, oy);
            [branch]
            if (all(p >= 0) & all(p < last))
            {
                float  d = abs(zTex.Load(int3(p, 0)).x);
                uint   m = asuint(mTex.Load(int3(p, 0)).x);
                float  dz = d - z;
                float  rel = min(abs(dz), abs(dz + depthBias)) * invZ;
                float2 off = float2(p) - at;
                float  score = (1.0f - saturate(rel * depthScale)) * (1.0f + (float)(m & 15u)) / (1.0f + dot(off, off));
                [branch]
                if ((d != 0.0f) & ((m >> 6u) == cls) & (score > best))
                {
                    float ndot = dot(decode_oct(mad(nTex.Load(int3(p, 0)).xy, 2.0f, -1.0f)), N);
                    if (ndot >= 0.75f)
                    {
                        best = score;
                        found = p;
                        foundRelDz = rel;
                        foundNdot = ndot;
                        foundMeta = m;
                    }
                }
            }
        }
    }
    return best > 0.0f;
}

#ifdef FAR_LEAF_PIXEL
// Far leaves (`far-leaves/`, LARP_GI_FAR_LEAVES): leaf pixels that cover more than FAR_LEAF_PIXEL units of the world,
// so that one pixel holds more than one leaf and which of them it shows changes with the jitter every frame. The
// title's rule (and the floor's) reads each such change as another surface and shortens the history, and what is
// left is one sample of a grainy gather: far crowns boil where light falls on them. For these pixels
// - this frame's light is always the mean of its like neighbours (far_leaf_moments), never one sample;
// - the history is kept whole as long as it reprojects, also one the search found, and once whole is blended over
//   FAR_LEAF_FRAMES frames;
// - the trail guard: the light around the pixel is looked at in every frame. Where the history lies further from
//   its mean than FAR_LEAF_CLIP standard errors and FAR_LEAF_REL of it, FAR_LEAF_STEP frames of the history are given
//   up, and one is gained in every frame it does not. A light that really changed fails in each frame, so the
//   history runs out in four (15, 11, 7, 3, 2 frames: about four fifths of the change is shown by then). Grain fails
//   in single frames, which the next ones win back, so it does not open the history as a hard clip would.
#ifndef FAR_LEAF_FRAMES
#define FAR_LEAF_FRAMES 30
#endif
#ifndef FAR_LEAF_CLIP
#define FAR_LEAF_CLIP 1.5f
#endif
#ifndef FAR_LEAF_REL
#define FAR_LEAF_REL 0.1f
#endif
#ifndef FAR_LEAF_STEP
#define FAR_LEAF_STEP 5
#endif
// The longest history the store holds (four bits).
static const int FAR_LEAF_WHOLE = 15;

static const int2 FAR_LEAF_OFFS[8] = {
    int2(-2, -2), int2(0, -2), int2(2, -2), int2(-2, 0),
    int2(2, 0),   int2(-2, 2), int2(0, 2),  int2(2, 2)
};

// As steady_moments, over two rings (two and four pixels away), and a neighbour is like only if it is a leaf where
// this pixel is one. `near` is the mean of the first ring alone (of both where that has fewer than STEADY_CLIP_MIN
// like pixels); the mean, spread and number are those of both rings, for the guard. `mask` has a bit for each like
// pixel of the first ring.
void far_leaf_moments(Texture2D<float4> diffTex, Texture2D<float4> zTex, Texture2D<float4> matTex,
                      int2 at, int2 last, float3 centre, float z, float2 zParams, uint cls, uint leaf, float scale,
                      out float3 near, out float3 mean, out float3 spread, out float n, out uint mask)
{
    float3 c0 = steady_comp(centre);
    float3 sum = c0;
    float3 sq = c0 * c0;
    n = 1.0f;
    mask = 0u;
    near = c0;
    float nearN = 1.0f;
    float invZ = 1.0f / max(9.99999975e-06f, z);
    [unroll]
    for (uint i = 0u; i < 16u; i++)
    {
        int3  p = int3(clamp(at + FAR_LEAF_OFFS[i & 7u] * (i < 8u ? 1 : 2), int2(0, 0), last), 0);
        float d = zTex.Load(p).x;
        float nz = zParams.x / ((zParams.y + 1.0f) - d);
        uint  m = asuint(matTex.Load(p).y);
        bool  ok = (d != 0.0f) & (abs(nz - z) * invZ < 0.0500000007f) & (steady_class(m) == cls) & ((m & 8u) == leaf);
        float3 c = steady_comp(diffTex.Load(p).xyz * scale);
        sum += select(ok, c, 0.0f);
        sq += select(ok, c * c, 0.0f);
        n += select(ok, 1.0f, 0.0f);
        if (i < 8u)
        {
            mask |= select(ok, 1u << i, 0u);
        }
        if (i == 7u)
        {
            near = sum;
            nearN = n;
        }
    }
    mean = sum / n;
    spread = sqrt(max(sq / n - mean * mean, 0.0f));
    near = select(nearN >= STEADY_CLIP_MIN, near / nearN, mean);
}

// The mean of `tex` over this pixel and the like pixels in `mask`, in the space the glossy and the translucent light
// are blended in, so a few very bright pixels weigh as they do in their history.
float3 far_leaf_mean(Texture2D<float4> tex, int2 at, int2 last, float3 centre, uint mask, float scale, float tonemapScale)
{
    float3 sum = tonemap_fwd(centre, tonemapScale);
    [unroll]
    for (uint i = 0u; i < 8u; i++)
    {
        float3 c = tex.Load(int3(clamp(at + FAR_LEAF_OFFS[i], int2(0, 0), last), 0)).xyz * scale;
        sum += select(((mask >> i) & 1u) != 0u, tonemap_fwd(c, tonemapScale), 0.0f);
    }
    return sum / (1.0f + (float)countbits(mask));
}
#endif
#endif

#if defined(GLOSS_FRAMES) && STEADY_FRAMES > 0
// The glossy indirect light's own rule (`gloss/`, section 7). The glossy output (tab1 +768, and its packed twin) takes
// its history length from the diffuse rule and nothing else: no fill, no longer blend. Its new light is about twice as
// wild as the diffuse's (recorded standing still at night: patches of 16 points change by 72 % a frame against 33 %),
// and it came out 3.7 times as jumpy. So, under a still view (STEADY_MOTION under STEADY_STILL) and on a wide lobe
// (rough4 from GLOSS_ROUGH: a mirror's light belongs to the view and keeps the title's rule):
// - the history is kept over twice the diffuse's frames, GLOSS_FRAMES at the most, on the pixel's own taps (not a
//   history the search found). A history the diffuse rule has shortened to n frames gives 2 n, so a light that changes
//   is followed at half the diffuse's speed at the worst and never slower;
// - with STEADY_FILL frames or fewer, the new glossy light is the mean of the like neighbours (gloss_fill), as the
//   diffuse's is: one raw sample is dark at most pixels and very bright at a few.
// GLOSS_ALWAYS (a test): GLOSS_FRAMES are kept wherever the last frame reprojects under a still view, whatever the
// diffuse rule says, also on a history the search found. It shows what the glossy light can gain at the most and
// lets a changed light trail; not for play.
// GLOSS_SIDE (a test): 1 the rule on the left half of the picture only, 2 on the right half. The history is one
// picture on both sides, so there is no border to see.
#define GLOSS_RULE 1
#ifndef GLOSS_ROUGH
#define GLOSS_ROUGH 0.8f
#endif
#ifndef GLOSS_SIDE
#define GLOSS_SIDE 0
#endif

// The glossy gather at `at`, already in the blend's space as `centre`, averaged with its eight neighbours two pixels
// apart that are the same class of surface at a like depth (the tests of steady_moments).
float3 gloss_fill(Texture2D<float4> specTex, Texture2D<float4> zTex, Texture2D<float4> matTex,
                  int2 at, int2 last, float3 centre, float z, float2 zParams, uint cls, float scale, float tonemapScale)
{
    static const int2 OFFS[8] = {
        int2(-2, -2), int2(0, -2), int2(2, -2), int2(-2, 0),
        int2(2, 0),   int2(-2, 2), int2(0, 2),  int2(2, 2)
    };
    float3 sum = centre;
    float  n = 1.0f;
    float  invZ = 1.0f / max(9.99999975e-06f, z);
    [unroll]
    for (uint i = 0u; i < 8u; i++)
    {
        int3  p = int3(clamp(at + OFFS[i], int2(0, 0), last), 0);
        float d = zTex.Load(p).x;
        float nz = zParams.x / ((zParams.y + 1.0f) - d);
        bool  ok = (d != 0.0f) & (abs(nz - z) * invZ < 0.0500000007f) &
                   (steady_class(asuint(matTex.Load(p).y)) == cls);
        float3 c = tonemap_fwd(specTex.Load(p).xyz * scale, tonemapScale);
        sum += select(ok, c, 0.0f);
        n += select(ok, 1.0f, 0.0f);
    }
    return sum / n;
}
#endif

#if defined(STEADY_LIGHTS_CLIP) && STEADY_FRAMES > 0
// The floor's test for the glossy and the translucent light (`lights-clip/` and `lights-clip-no-hold/`,
// LARP_GI_LIGHTS_CLIP: a test, compiled in by those two files only). The floor keeps up to STEADY_FRAMES frames of all
// three lights where the title's own rule would keep one or two, and its test watches the matte light alone. Where the
// matte light stays as it was and the glossy light does not (wet ground or dark metal that a car's lamps have just
// left), the old glossy light stayed for the floor's frames: a trail. Here each of the two lights is held against
// this frame's like gathers of its own, by the matte light's rule and numbers (STEADY_CLIP, STEADY_CLIP_REL,
// STEADY_CLIP_MIN) in the space it is blended in. A history outside takes the title's own length for that light and
// is drawn into the range; one inside, or one with fewer like pixels than the test needs (thin cover), is kept as
// before.
// Not under the hold: a pixel the view rests on has the hold's own guards for these lights. And not on a pixel with
// the leaf mark (LIGHTS_CLIP_LEAVES 0): a leaf's light is grain from frame to frame, a test by it would cut the
// history the floor is there to keep, and the light on leaves would go up and down again.
#if defined(FAR_LEAF_PIXEL) || defined(GLOSS_RULE) || defined(FOLIAGE_FRAMES) || defined(STILL_FRAMES)
#error "the lights' clip is written for the steady program with or without the hold: not with the older rules"
#endif
#define LIGHTS_CLIP_RULE 1
#ifndef LIGHTS_CLIP_LEAVES
#define LIGHTS_CLIP_LEAVES 0
#endif

// Whether `was`, a light's history in the blend's space, lies outside the gathers of `tex` at `at` and its eight
// neighbours two pixels apart that are the same class of surface at a like depth (the tests of steady_moments;
// `centre` is the pixel's own gather in that space). If it does, it is drawn into their range.
bool lights_cut(Texture2D<float4> tex, Texture2D<float4> zTex, Texture2D<float4> matTex,
                int2 at, int2 last, float3 centre, float z, float2 zParams, uint cls, float scale, float tonemapScale,
                inout float3 was)
{
    static const int2 OFFS[8] = {
        int2(-2, -2), int2(0, -2), int2(2, -2), int2(-2, 0),
        int2(2, 0),   int2(-2, 2), int2(0, 2),  int2(2, 2)
    };
    float3 sum = centre;
    float3 sq = centre * centre;
    float  n = 1.0f;
    float  invZ = 1.0f / max(9.99999975e-06f, z);
    [unroll]
    for (uint i = 0u; i < 8u; i++)
    {
        int3  p = int3(clamp(at + OFFS[i], int2(0, 0), last), 0);
        float d = zTex.Load(p).x;
        float nz = zParams.x / ((zParams.y + 1.0f) - d);
        bool  ok = (d != 0.0f) & (abs(nz - z) * invZ < 0.0500000007f) &
                   (steady_class(asuint(matTex.Load(p).y)) == cls);
        float3 c = tonemap_fwd(tex.Load(p).xyz * scale, tonemapScale);
        sum += select(ok, c, 0.0f);
        sq += select(ok, c * c, 0.0f);
        n += select(ok, 1.0f, 0.0f);
    }
    float3 mean = sum / n;
    float3 spread = sqrt(max(sq / n - mean * mean, 0.0f));
    float3 room = mad(STEADY_CLIP * rsqrt(n), spread, mad(STEADY_CLIP_REL, mean, 9.99999975e-05f));
    bool   cut = (n >= STEADY_CLIP_MIN) & any(abs(was - mean) > room);
    was = select(cut, clamp(was, mean - room, mean + room), was);
    return cut;
}
#endif

// The hold is on unless a file asks for one of the older rules or sets HOLD_FRAMES 0.
#ifndef HOLD_FRAMES
#if defined(FAR_LEAF_PIXEL) || defined(GLOSS_FRAMES) || defined(FOLIAGE_FRAMES) || defined(STILL_FRAMES)
#define HOLD_FRAMES 0
#else
#define HOLD_FRAMES 96
#endif
#endif

#if HOLD_FRAMES > 0 && STEADY_FRAMES > 0
// The hold: one rule for the matte, the glossy and the translucent light of a pixel the view rests on.
//
// What it is for. Drawn at fewer points than shown, a leaf and what lies behind it take turns under a pixel with the
// jitter. Recorded at a porch at night, standing still (1712 x 960): the history is read at the pixel's own place, and
// there the surface of the last frame is another one in 28 of 100 pixels in every frame (on leaves 38: the normal in
// 27, the class in 7, the depth in 4). Such a pixel took the history of the nearest like pixel, one pixel's worth of
// grain and eight frames of it at the most, and the title's own rule and the floor's guard cut what was left as soon
// as one frame's light lay outside. The probes' light is alike over 32 pixels and changes by a third from frame to
// frame, so with a few frames of memory whole patches go up and down, slowly: the light boils. Held at a constant it
// is gone. With the history kept whatever lay under the pixel it was calmer but dark: a pixel that showed the sky has
// no light to keep, and a leaf took the light of what lies behind it.
//
// The rule, where the view moves less than HOLD_VIEW pixels a frame by the camera's matrices and the surface less
// than HOLD_OWN by its motion vector (so the jitter's own step does not count as motion):
// - a history is only ever taken from the same class of surface at a like depth, as before. With none of the pixel's
//   own taps like it, the six by six pixels around them are looked through and the best like pixel of each quarter is
//   taken: the mean of up to four histories, weighed by likeness, nearness and length, with their own length
//   (hold_search). A pixel of the same class and depth that faces elsewhere counts HOLD_TIER of one that faces alike,
//   so it is only taken where nothing better is in its quarter: a leaf among leaves keeps a memory. No light crosses
//   to another kind of surface or another depth, and none is lost to the sky;
// - a whole history is blended over HOLD_FRAMES frames, in the spaces the title blends in: the matte light, the
//   glossy light on a wide lobe (rough4 from HOLD_ROUGH) and the translucent light. The new light is the pixel's own
//   sample as before (the mean of its like neighbours only while the history is short): nothing is smoothed over
//   points. The title's rule and the floor cut a history by how well it reprojects and by the ambient occlusion; at
//   rest neither says anything about the light, and the cuts are what let the grain through;
// - a light that really changes: the mean new light of the like pixels around (two apart, nine at the most) is held
//   against the mean history of the same pixels, so what differs from pixel to pixel by the surface cancels. With no
//   change the two differ by HOLD_RATIO or more in one frame of six, either way (the probes' stray hits), but seldom
//   for long. A frame brighter by HOLD_RATIO counts one up, a darker one one down, a frame on the other side takes it
//   back, a frame inside takes one off. HOLD_UP frames up or HOLD_DOWN down give the history up for all three lights:
//   HOLD_OPEN frames are left, with the neighbours' mean as the new light, and it grows whole again in five frames;
//   none are left where the old light was more than HOLD_GONE times the new one.
//   A change by less than HOLD_RATIO is followed at the long blend's own pace;
// - the glossy and the translucent light are held against their own histories in the same way (HOLD_LIGHTS, by
//   HOLD_RATIO_LIGHTS): a dark metal has next to no matte light, so the matte light alone never said that a lamp had
//   gone, and its glare stayed for seconds. A pixel without a like neighbour (a lone leaf) had no guard at all: it
//   gives a light up that is HOLD_LONE times the brightest new one around it, whatever is there;
// - beside something that moves by itself (a car, a person) no more than HOLD_BESIDE frames are kept: the soft shadow
//   under a car dims the road by less than HOLD_RATIO, so the long blend drew it out behind the car as a smear. Looked
//   for on three rings of up to HOLD_REACH metres, on surfaces not much nearer or farther. Leaves do not count, they
//   sway all the time, and they keep their long blend. The rings reach past the shadow, so the light is whole again
//   before the long memory comes back.
//
// The count lives in the four bits of the history's length, as in `steps/` of native/steady-leaves: 1 to 6 frames,
// 7 whole, 8 to 10 whole with one to three frames up, 11 to 15 with one to five down. The store is one picture, so
// every pixel is counted this way with HOLD_FRAMES, also where the view moves: there the title's rule and the floor
// run as before, on a history that counts as whole from its seventh frame.
// HOLD_SIDE (a test): 1 the rule on the left half of the picture only, 2 on the right half. The other half runs as
// without the hold and counts its history as before, so it is today's picture to compare with (a pixel reads the
// count by its own side: wrong only for the few taps across the middle line).
#define HOLD_RULE 1
#if defined(FAR_LEAF_PIXEL) || defined(GLOSS_RULE) || defined(FOLIAGE_FRAMES) || defined(STILL_FRAMES)
#error "the hold keeps the count in the history's bits and has its own long blend: not with the other variants"
#endif
#ifndef HOLD_VIEW
#define HOLD_VIEW 1.5f
#endif
#ifndef HOLD_OWN
#define HOLD_OWN 1.5f
#endif
// HOLD_MOVING 1: the hold also where the view moves (LARP_GI_HOLD_MOVING, on unless turned off: `hold-rest/` is the
// program with 0). At rest the light was calm and with the first step of the camera it boiled: 2.7 pixels a frame
// (a slow pan, 1712 x 960) is past HOLD_VIEW, and there the title's rule and the floor keep eight frames at the most
// and one to three in corners, where its ambient occlusion cuts them (caps on a rack, shelves, the wall behind hooks):
// the probes' grain in patches, which Ray Reconstruction draws out into blotches that change with every frame. The
// matte light lies on the surface, so where the last frame's point is found again by the motion vector its memory is as
// good as at rest. So a surface that does not move by itself (HOLD_OWN) is held under a moving view too, with these
// differences:
// - the history is the reprojection's four pixels alone; with none of them like this surface, the nearest like pixel is
//   taken as without the hold (steady_search) and counts the floor's frames at the most. The six by six are not looked
//   through: what the view has just uncovered must not take the light of what stood in front of it;
// - a whole history is blended over HOLD_MOVING_FRAMES, not HOLD_FRAMES: every frame reads the history between four
//   pixels, which spreads it a little, and a shorter memory keeps the light's fine shape under the hooks;
// - the guard reads the last frame's light where the view's step puts these pixels (to the nearest pixel).
// The glossy and the translucent light keep the title's test of the view's direction (viewAlign) as before.
#ifndef HOLD_MOVING
#define HOLD_MOVING 1
#endif
#ifndef HOLD_MOVING_FRAMES
#define HOLD_MOVING_FRAMES 32
#endif
#ifndef HOLD_ROUGH
#define HOLD_ROUGH 0.8f
#endif
// HOLD_GLOSS: the glossy light of every smoother surface too, rough4 from HOLD_GLOSS up to HOLD_ROUGH. A metal shows
// nothing else, the title gathers it with one ray a pixel that lean the same way all over a small thing, and it keeps
// that light for 1 / (1 - 0.94 rough4) frames, next to none on such a metal: in the shop the plates behind the caps'
// hooks changed as a whole by 7 % from frame to frame, before Ray Reconstruction (which gave 8 % on) and with raw
// reflections or without; with this light at nothing the plates are black. It is held for HOLD_MOVING_FRAMES at the
// most, until the view has turned around the point by HOLD_LAG (radians, 14 degrees): what such a surface mirrors
// changes with the view, and a longer memory would show where it was seen from before. With 32 frames in a slow pan the
// jumps before Ray Reconstruction went from 7.3 to 2.4 % and the grain down to the painted wall's (one start each, 27 December).
// What changes by itself is seen by the guard (HOLD_LIGHTS), and beside a car no more than HOLD_BESIDE frames are
// kept. Only with HOLD_MOVING; HOLD_ROUGH's value turns it off.
#ifndef HOLD_GLOSS
#define HOLD_GLOSS 0.0f
#endif
#ifndef HOLD_LAG
#define HOLD_LAG 0.24f
#endif
#if HOLD_MOVING
#define HOLD_GUARD HOLD_GLOSS
#else
#define HOLD_GUARD HOLD_ROUGH
#endif
#ifndef HOLD_SIDE
#define HOLD_SIDE 0
#endif
// HOLD_ROUND 1: where held, the matte light is stored rounded up or down by its remainder (pack_rgb9e5_dice), and on
// a wide lobe the glossy light's 11/11/10-bit copy likewise (hold_round_copy). Measured at a porch roof at night
// (eyes-49, 1712 x 960): the long blend moves a pixel by a 96th of the difference a frame, which on a quiet surface
// is under half a store step in 95 % of the pixel-frames, so the stored matte light did not move (equal to the
// history in 85 %) and sat 15 to 19 steps under the incoming light in every colour: 4.5 % of blue, 16 % of red. The
// glossy history comes back through the 11/11/10-bit copy, which is cut off downward on every write (0.6, 0.7 and
// 1.5 % a frame): 7, 9 and 18 % lost at 15 frames, 37, 38 and 59 % at 96.
// The translucent light has the matte light's nine-bit store and the same long blend, and is stored the same way.
// The threshold is drawn from the pixel's place, the new light's digits and the pixel's depth (hold_dice): without
// the depth, light that is exactly nothing in many frames gave a pixel one threshold every time.
// Shown in a model of the store alone (made-up light, one pixel's own history, 96 frames, no search and no guard,
// hold_dice as written, the depth one of 32 or of 18 values in turn), red/green/blue: with nothing in 80 % of the
// frames the glossy level was off by up to 5 % and by 116 % in blue with 28, 19 and 174 % of spread from pixel to
// pixel, and is within 1 % and 2 to 4 % over in blue with 11, 11 and 18 to 23 % (the light's own is 10; a threshold
// drawn anew every frame gives 10, 10 and 11); after the light went out, a third of the pixels (two thirds in blue)
// kept over a quarter for 200 frames, now none in red and green and 2 to 7 % in blue. The translucent light of a
// noisy leaf was off by up to 6 % to the nearest step and is within 0.6 % by the remainder, the model's own scatter.
// Not shown by the model: how many different depths a pixel sees at rest in the game (with one, a surface squarely
// facing the camera, nothing is gained), and how the translucent history comes back (assumed: as stored).
// At the porch at night, one start each (the rule before it twice): the level at roof, gutter, wall and rail is the same
// within 1 %, palms, tree, bush and fronds are no less calm, and the pass takes the same 0.67 ms (RTX 4070 SUPER, 1440p, DLSS Quality).
#ifndef HOLD_ROUND
#define HOLD_ROUND 1
#endif
#ifndef HOLD_TIER
#define HOLD_TIER 0.05f
#endif
#ifndef HOLD_UP
#define HOLD_UP 4
#endif
#ifndef HOLD_DOWN
#define HOLD_DOWN 6
#endif
#ifndef HOLD_OPEN
#define HOLD_OPEN 2
#endif
#ifndef HOLD_RATIO
#define HOLD_RATIO 2.0f
#endif
#ifndef HOLD_BESIDE
#define HOLD_BESIDE 4
#endif
#ifndef HOLD_REACH
#define HOLD_REACH 2.4f
#endif
// How far such a thing goes in a frame at the least, in pixels, more than the view does here.
#ifndef HOLD_MOVES
#define HOLD_MOVES 2.0f
#endif
#ifndef HOLD_LIGHTS
#define HOLD_LIGHTS 1
#endif
#ifndef HOLD_RATIO_LIGHTS
#define HOLD_RATIO_LIGHTS 3.0f
#endif
#ifndef HOLD_LONE
#define HOLD_LONE 4.0f
#endif
#ifndef HOLD_GONE
#define HOLD_GONE 6.0f
#endif
static const int HOLD_WHOLE = 7;
static const int HOLD_COUNT = 15;

// The stored value of a whole history with `run` failing frames (above 0 up, below 0 down), and back.
int hold_store(int run)
{
    int kept = clamp(run, 1 - HOLD_DOWN, HOLD_UP - 1);
    return HOLD_WHOLE + select(kept < 0, HOLD_UP - 1 - kept, kept);
}

int hold_run(int stored)
{
    int past = max(stored - HOLD_WHOLE, 0);
    return select(past >= HOLD_UP, HOLD_UP - 1 - past, past);
}

// The frames a stored value stands for.
float4 hold_frames(uint4 stored)
{
    return select(stored >= (uint)HOLD_WHOLE, (float)HOLD_COUNT, (float4)stored);
}

#if HOLD_BESIDE > 0
// Whether something that moves by itself lies beside this pixel (see the rule above). `metre`: a metre here, in pixels.
bool hold_beside(Texture2D<float4> mvTex, Texture2D<float4> zTex, Texture2D<float4> matTex, SamplerState s, int2 pix, int2 last,
                 float2 texel, float2 toPixels, float2 viewStep, float2 cam8xy, float z, float metre)
{
    static const float2 AT[8] = { float2(1.0f, 0.0f), float2(0.7071f, 0.7071f), float2(0.0f, 1.0f), float2(-0.7071f, 0.7071f),
                                  float2(-1.0f, 0.0f), float2(-0.7071f, -0.7071f), float2(0.0f, -1.0f), float2(0.7071f, -0.7071f) };
    static const float RING[3] = { 0.2f, 0.5f, 1.0f };
    // Far away the whole reach is a few pixels: one ring sees it. The motion first, the rest only where something moves.
    uint rings = (HOLD_REACH * metre < 6.0f) ? 8u : 24u;
    bool beside = false;
    [loop]
    for (uint i = 0u; (i < rings) & !beside; i++)
    {
        float  reach = clamp(RING[i / 8u] * HOLD_REACH * metre, 2.0f + 2.0f * (float)(i / 8u), 160.0f);
        int2   p = clamp(pix + int2(round(AT[i & 7u] * reach)), 0, last);
        float2 own = mvTex.SampleLevel(s, (float2(p) + 0.5f) * texel, 0.0f).xy * toPixels - viewStep;
        [branch]
        if (dot(own, own) > HOLD_MOVES * HOLD_MOVES)
        {
            float there = cam8xy.x / ((cam8xy.y + 1.0f) - zTex.Load(int3(p, 0)).x);
            bool  leaf = (asuint(matTex.Load(int3(p, 0)).y) & 8u) != 0u;
            beside = !leaf & (abs(there - z) < 1.5f * HOLD_REACH);
        }
    }
    return beside;
}
#endif

// As steady_search, but the best like pixel of each quarter of the six by six is kept (x: left, right; y: upper,
// lower), with its score as its weight.
bool hold_search(Texture2D<float4> zTex, Texture2D<float4> nTex, Texture2D<float4> mTex,
                 int2 base, float2 at, int2 last, float z, float3 N, uint cls,
                 float depthScale, float depthBias,
                 out int4 foundX, out int4 foundY, out float4 foundW, out float4 foundRelDz, out float4 foundNdot,
                 out uint4 foundMeta)
{
    // (a quarter with no like pixel keeps a place inside the picture and no weight)
    foundX = clamp(base.x, 0, last.x);
    foundY = clamp(base.y, 0, last.y);
    foundW = 0.0f;
    foundRelDz = 0.0f;
    foundNdot = 0.0f;
    foundMeta = 0u;
    float invZ = 1.0f / max(9.99999975e-06f, z);
    [loop]
    for (int oy = -2; oy <= 3; oy++)
    {
        [loop]
        for (int ox = -2; ox <= 3; ox++)
        {
            int2 p = base + int2(ox, oy);
            [branch]
            if (all(p >= 0) & all(p < last))
            {
                float  d = abs(zTex.Load(int3(p, 0)).x);
                uint   m = asuint(mTex.Load(int3(p, 0)).x);
                float  dz = d - z;
                float  rel = min(abs(dz), abs(dz + depthBias)) * invZ;
                float2 off = float2(p) - at;
                float  score = (1.0f - saturate(rel * depthScale)) * (1.0f + hold_frames(m & 15u).x) / (1.0f + dot(off, off));
                bool4  quarter = (int4(0, 1, 2, 3) == (select(ox >= 1, 1, 0) + select(oy >= 1, 2, 0)));
                float  best = dot(select(quarter, foundW, 0.0f), 1.0f);
                [branch]
                if ((d != 0.0f) & ((m >> 6u) == cls) & (score > best))
                {
                    float ndot = dot(decode_oct(mad(nTex.Load(int3(p, 0)).xy, 2.0f, -1.0f)), N);
                    score = select(ndot >= 0.75f, score, score * HOLD_TIER);
                    if (score > best)
                    {
                        foundW = select(quarter, score, foundW);
                        foundX = select(quarter, p.x, foundX);
                        foundY = select(quarter, p.y, foundY);
                        foundRelDz = select(quarter, rel, foundRelDz);
                        foundNdot = select(quarter, ndot, foundNdot);
                        foundMeta = select(quarter, m, foundMeta);
                    }
                }
            }
        }
    }
    return any(foundW > 0.0f);
}

// A history's four values: of the reprojection's four pixels (a gather), or of the four the search found.
void hold_taps(Texture2D<float4> tex, float2 gatherUV, bool spread, int4 x, int4 y,
               out float4 r, out float4 g, out float4 b)
{
    [branch]
    if (spread)
    {
        float3 t0 = tex.Load(int3(x.x, y.x, 0)).xyz;
        float3 t1 = tex.Load(int3(x.y, y.y, 0)).xyz;
        float3 t2 = tex.Load(int3(x.z, y.z, 0)).xyz;
        float3 t3 = tex.Load(int3(x.w, y.w, 0)).xyz;
        r = float4(t0.x, t1.x, t2.x, t3.x);
        g = float4(t0.y, t1.y, t2.y, t3.y);
        b = float4(t0.z, t1.z, t2.z, t3.z);
    }
    else
    {
        r = tex.GatherRed(s1, gatherUV);
        g = tex.GatherGreen(s1, gatherUV);
        b = tex.GatherBlue(s1, gatherUV);
    }
}

// The like neighbours the guard looks at, two pixels away: the four corners first, then the four sides.
#ifndef HOLD_NEAR
#define HOLD_NEAR 8
#endif
static const int2 HOLD_OFFS[8] = {
    int2(-2, -2), int2(2, -2), int2(-2, 2), int2(2, 2),
    int2(0, -2),  int2(-2, 0), int2(2, 0),  int2(0, 2)
};

// As steady_moments, and beside the new light's mean the mean of the last frame's light (`histTex`, at the same
// pixels where the view rests, `shift` pixels on where it moves) over the neighbours that were this depth then too (a leaf's neighbour may have shown the
// sky), and this pixel's own history. `mask` has a bit for each like neighbour.
void hold_moments(Texture2D<float4> diffTex, Texture2D<float4> histTex, Texture2D<float4> zTex, Texture2D<float4> matTex,
                  Texture2D<float4> histZTex, int2 at, int2 last, float3 centre, float3 centreHist, float z, float2 zParams,
                  uint cls, float scale, float histScale,
#if HOLD_MOVING
                  int2 shift,
#endif
                  out float3 mean, out float3 spread, out float3 nowMean, out float3 histMean, out float n, out uint mask)
{
    float3 c0 = steady_comp(centre);
    float3 sum = c0;
    float3 sq = c0 * c0;
    float3 now = c0;
    float3 hist = steady_comp(centreHist);
    float  both = 1.0f;
    n = 1.0f;
    mask = 0u;
    float  invZ = 1.0f / max(9.99999975e-06f, z);
    [unroll]
    for (uint i = 0u; i < (uint)HOLD_NEAR; i++)
    {
        int3  p = int3(clamp(at + HOLD_OFFS[i], int2(0, 0), last), 0);
        float d = zTex.Load(p).x;
        float nz = zParams.x / ((zParams.y + 1.0f) - d);
        bool  ok = (d != 0.0f) & (abs(nz - z) * invZ < 0.0500000007f) &
                   (steady_class(asuint(matTex.Load(p).y)) == cls);
#if HOLD_MOVING
        int3  q = int3(clamp(p.xy + shift, int2(0, 0), last), 0);
#else
        int3  q = p;
#endif
        bool  was = ok & (abs(abs(histZTex.Load(q).x) - z) * invZ < 0.0500000007f);
        float3 c = steady_comp(diffTex.Load(p).xyz * scale);
        float3 h = steady_comp(histTex.Load(q).xyz * histScale);
        sum += select(ok, c, 0.0f);
        sq += select(ok, c * c, 0.0f);
        n += select(ok, 1.0f, 0.0f);
        now += select(was, c, 0.0f);
        hist += select(was, h, 0.0f);
        both += select(was, 1.0f, 0.0f);
        mask |= select(ok, 1u << i, 0u);
    }
    mean = sum / n;
    spread = sqrt(max(sq / n - mean * mean, 0.0f));
    nowMean = now / both;
    histMean = hist / both;
}

// A light's level in the guard's space.
float hold_level(float3 c)
{
    return dot(steady_comp(c), LUMA_WEIGHTS);
}

// One light's mean level over this pixel and the like neighbours in `mask`: new (x) and as the last frame left it (y).
float2 hold_levels(Texture2D<float4> tex, Texture2D<float4> histTex, int2 at, int2 last, uint mask, float scale, float histScale
#if HOLD_MOVING
                   , int2 shift
#endif
                   )
{
#if HOLD_MOVING
    float2 sum = float2(hold_level(tex.Load(int3(at, 0)).xyz * scale),
                        hold_level(histTex.Load(int3(clamp(at + shift, int2(0, 0), last), 0)).xyz * histScale));
#else
    float2 sum = float2(hold_level(tex.Load(int3(at, 0)).xyz * scale), hold_level(histTex.Load(int3(at, 0)).xyz * histScale));
#endif
    float  n = 1.0f;
    [unroll]
    for (uint i = 0u; i < (uint)HOLD_NEAR; i++)
    {
        [branch]
        if (((mask >> i) & 1u) != 0u)
        {
            int3 p = int3(clamp(at + HOLD_OFFS[i], int2(0, 0), last), 0);
#if HOLD_MOVING
            int3 q = int3(clamp(p.xy + shift, int2(0, 0), last), 0);
#else
            int3 q = p;
#endif
            sum += float2(hold_level(tex.Load(p).xyz * scale), hold_level(histTex.Load(q).xyz * histScale));
            n += 1.0f;
        }
    }
    return sum / n;
}

// The brightest new level of one light at this pixel and all neighbours, like it or not.
float hold_top(Texture2D<float4> tex, int2 at, int2 last, float scale)
{
    float top = hold_level(tex.Load(int3(at, 0)).xyz * scale);
    [unroll]
    for (uint i = 0u; i < (uint)HOLD_NEAR; i++)
    {
        top = max(top, hold_level(tex.Load(int3(clamp(at + HOLD_OFFS[i], int2(0, 0), last), 0)).xyz * scale));
    }
    return top;
}

// 1: this light has come up by `ratio` (x new, y old), -1: it has gone down by it, 0: neither.
int hold_way(float2 level, float ratio)
{
    return select(level.x > mad(ratio, level.y, 9.99999975e-05f), 1, select(level.y > mad(ratio, level.x, 9.99999975e-05f), -1, 0));
}

// The mean of `tex` over this pixel (`centre`, already in the blend's space) and the like neighbours in `mask` that
// have this light at all, in the space the glossy and the translucent light are blended in.
float3 hold_fill(Texture2D<float4> tex, int2 at, int2 last, float3 centre, uint mask, float scale, float tonemapScale)
{
    float3 sum = centre;
    float  n = 1.0f;
    [unroll]
    for (uint i = 0u; i < (uint)HOLD_NEAR; i++)
    {
        float3 c = tex.Load(int3(clamp(at + HOLD_OFFS[i], int2(0, 0), last), 0)).xyz * scale;
        bool   ok = (((mask >> i) & 1u) != 0u) & ((c.x + c.y + c.z) > 0.0f);
        sum += select(ok, tonemap_fwd(c, tonemapScale), 0.0f);
        n += select(ok, 1.0f, 0.0f);
    }
    return sum / n;
}
#endif

[WaveSize(32)]
[numthreads(8, 4, 1)]
void main(uint3 dtid : SV_DispatchThreadID)
{
    const uint2 pix = dtid.xy;
    const float2 pixF = float2(pix);
    const uint t0Base = (ud[1].x >> 5u) << 2u;
    const uint t1Base = (ud[1].y >> 5u) << 2u;

    // 1. Load main CBV and screen-bounds early-out.
    uint cbMainBase;
    ByteAddressBuffer cbMain = open_cbv_word(table_word_at(t1Base, 896u), cbMainBase);
    float4 screenParams = asfloat(cbMain.Load4(min(cbMainBase + 16u, RAW_MAX_OFFSET)));
    float2 maxCoord = screenParams.xy - 1.0f;
    if ((pixF.x > maxCoord.x) | (pixF.y > maxCoord.y))
    {
        return;
    }

    uint4 cbMain32 = cbMain.Load4(min(cbMainBase + 32u, RAW_MAX_OFFSET));
    const uint enableReproj = cbMain32.x;
    const uint packFlag     = cbMain32.w;

    uint camBase;
    ByteAddressBuffer camBuf = open_raw_word(table_word_at(t1Base, 0u), camBase);

    // 2. Depth == 0 or optional 16x16 tile skip mask -> unified early clear.
    Texture2D<float4> depthTex = ResourceDescriptorHeap[min(table_word_at(t0Base, 2752u), NULL_VIEW_SLOT)];
    float depth = depthTex.Load(int3(pix, 0)).x;
    bool doClear = (depth == 0.0f);
    if (!doClear)
    {
        uint cbTileBase;
        ByteAddressBuffer cbTile = open_cbv_word(table_word_at(t0Base, 3936u), cbTileBase);
        uint2 tileEnable = cbTile.Load2(min(cbTileBase + 2520u, RAW_MAX_OFFSET)); // +2512 .zw
        if ((tileEnable.x != 0u) & (tileEnable.y != 0u))
        {
            Texture2D<float4> tileMaskTex = ResourceDescriptorHeap[min(table_word_at(t0Base, 1792u), NULL_VIEW_SLOT)];
            doClear = (asuint(tileMaskTex.Load(int3(pix >> 4u, 0)).x) != 0u);
        }
    }

    if (doClear)
    {
        uint4 uavPack = t_tables.Load4(t1Base + 80u); // tab1 + 640, 672, 704, 736
        if (packFlag != 0u)
        {
            RWTexture2D<float4> outDiffP = ResourceDescriptorHeap[min(uavPack.w, NULL_VIEW_SLOT)];
            RWTexture2D<float4> outSpecP = ResourceDescriptorHeap[min(uavPack.x, NULL_VIEW_SLOT)];
            outDiffP[pix] = 0.0f;
            outSpecP[pix] = 0.0f;
        }
        else
        {
            RWTexture2D<float4> outDiffU = ResourceDescriptorHeap[min(uavPack.z, NULL_VIEW_SLOT)];
            RWTexture2D<float4> outSpecU = ResourceDescriptorHeap[min(uavPack.y, NULL_VIEW_SLOT)];
            outDiffU[pix] = 0.0f;
            outSpecU[pix] = 0.0f;
        }

        float clearDepth = asfloat(camBuf.Load(raw_off(camBase, 56u)));
        uint3 uavGbuf = t_tables.Load3(t1Base + 64u); // tab1 + 512, 544, 576
        RWTexture2D<float4> outLinearDepth = ResourceDescriptorHeap[min(uavGbuf.x, NULL_VIEW_SLOT)];
        RWTexture2D<float4> outNormalOct   = ResourceDescriptorHeap[min(uavGbuf.z, NULL_VIEW_SLOT)];
        outLinearDepth[pix] = clearDepth.xxxx;
        outNormalOct[pix]   = 0.0f;
        return;
    }

    // 3. Batch-load tab1 descriptor slots (6 Load4 + 1 Load3 replaces 27 scalar table loads).
    uint3 tab1_032 = t_tables.Load3(t1Base + 4u);  // +32 prevDepth, +64 gbufNorm, +96 curTrans
    uint4 tab1_128 = t_tables.Load4(t1Base + 16u); // +128 prevMeta, +160 prevSpec, +192 gbufRough, +224 halfDepthAo
    uint4 tab1_256 = t_tables.Load4(t1Base + 32u); // +256 giFlags,  +288 prevDiff, +320 prevHalf,  +352 curSpec
    uint4 tab1_384 = t_tables.Load4(t1Base + 48u); // +384 curHalf,  +416 prevTrans,+448 prevNorm,  +480 curDiff
    uint4 tab1_512 = t_tables.Load4(t1Base + 64u); // +512 outZ,     +544 outMeta,  +576 outNorm,   +608 outSpec2P
    uint4 tab1_640 = t_tables.Load4(t1Base + 80u); // +640 outSpecP, +672 outSpecU, +704 outDiffU,  +736 outDiffP
    uint4 tab1_768 = t_tables.Load4(t1Base + 96u); // +768 outSpecA, +800 outSpec2U,+832 outHalf,   +864 cbPrevVP

    const float2 uv = saturate((pixF + 0.5f) * screenParams.zw);

    // 4. Load current G-buffer, exposure, camera basis, and motion vector.
    Texture2D<float4> gbufNormTex  = ResourceDescriptorHeap[min(tab1_032.y, NULL_VIEW_SLOT)];
    Texture2D<float4> gbufRoughTex = ResourceDescriptorHeap[min(tab1_128.z, NULL_VIEW_SLOT)];
    Texture2D<float4> curDiffTex   = ResourceDescriptorHeap[min(tab1_384.w, NULL_VIEW_SLOT)];
    Texture2D<float4> gbufMatTex   = ResourceDescriptorHeap[min(table_word_at(t0Base, 1856u), NULL_VIEW_SLOT)];
    Texture2D<float4> mvTex        = ResourceDescriptorHeap[min(table_word_at(t0Base, 2080u), NULL_VIEW_SLOT)];

    uint expBase;
    ByteAddressBuffer expBuf = open_raw_word(table_word_at(t0Base, 736u), expBase);
    float2 expCur = asfloat(expBuf.Load2(raw_off(expBase, 0u)));

    float3 normRGB   = gbufNormTex.Load(int3(pix, 0)).xyz;
    uint   roughWord = asuint(gbufRoughTex.Load(int3(pix, 0)).x);
    uint   matFlags  = asuint(gbufMatTex.Load(int3(pix, 0)).y);
    float3 curDiff   = curDiffTex.Load(int3(pix, 0)).xyz * expCur.x;
    float2 mv        = mvTex.SampleLevel(s0, uv, 0.0f).xy;

    float4 cam8    = asfloat(camBuf.Load4(raw_off(camBase, 8u)));
    float4 cam24   = asfloat(camBuf.Load4(raw_off(camBase, 24u)));
    float3 cam40   = asfloat(camBuf.Load3(raw_off(camBase, 40u)));
    float2 mvScale = asfloat(camBuf.Load2(raw_off(camBase, 76u)));

    // Decode 24-bit packed 12+12 octahedral normal.
    uint3 n8 = uint3(255.0f * normRGB);
    uint n24 = n8.x | (n8.y << 8u) | (n8.z << 16u);
    float2 octRaw = mad(0.000488400517f, float2(n24 & 4095u, (n24 >> 12u) & 4095u), -1.0f);
    float3 N = decode_oct(octRaw);

    // Decode roughness and material surface class (branchless).
    uint roughBits3 = (roughWord >> 4u) & 7u;
    uint roughBits4 = roughWord & 15u;
    bool roughBit7  = ((roughWord >> 7u) & 1u) != 0u;
    float rough3 = (float)roughBits3 * 0.142857149f;
    float rough4 = (float)roughBits4 * 0.0666666701f;

    uint matId3 = matFlags & 7u;
    uint matId2 = matFlags & 3u;
    bool isMat1 = (matId2 == 1u);
    bool isMat2 = (matId3 == 2u);
    bool isMat1Or2 = isMat1 | isMat2;
    uint surfaceClass = select(isMat1, 1u,
        select(isMat2, 2u,
        select((matId3 == 3u) | ((matFlags & 64u) != 0u), 3u, 0u)));

    // Reconstruct linear depth and view/world-relative position.
    float2 ndc = float2(mad(uv.x, 2.0f, -1.0f), mad(uv.y, -2.0f, 1.0f));
    float linearZ = cam8.x / ((cam8.y + 1.0f) - depth);
    float3 rayDir = float3(
        mad(cam8.z,  ndc.x, mad(cam8.w,  ndc.y, cam24.x)),
        mad(cam24.y, ndc.x, mad(cam24.z, ndc.y, cam24.w)),
        mad(cam40.x, ndc.x, mad(cam40.y, ndc.y, cam40.z)));
    float3 pos = rayDir * linearZ;

    // Reprojected UV and gather coordinates.
    float2 prevUV = mad(mvScale, mv, uv);
    float2 prevPixF = mad(screenParams.xy, prevUV, -0.5f);
    float2 gatherUV = (floor(prevPixF) + 1.0f) * screenParams.zw;

    // 5. Temporal reprojection and diffuse GI accumulation.
    float4 reprojW = 0.0f;
    float3 diffOut = curDiff;
#if STEADY_FRAMES > 0
    bool   steadyBlended = false;
#endif
#ifdef GLOSS_RULE
    bool   glossStill = false;
    bool   glossFound = false;
#endif
#ifdef HOLD_RULE
    bool   held = false;
    bool   beside = false;
#if HOLD_MOVING
    // The view rests on this pixel (HOLD_VIEW); where it moves, how far the last frame's pixels lie from this one's.
    bool   holdRests = true;
    int2   holdShift = int2(0, 0);
#endif
#if HOLD_SIDE == 1
    const bool holdSide = pixF.x < 0.5f * screenParams.x;
#elif HOLD_SIDE == 2
    const bool holdSide = pixF.x >= 0.5f * screenParams.x;
#else
    const bool holdSide = true;
#endif
    bool   holdSpread = false;
    int4   holdX = 0;
    int4   holdY = 0;
    int    holdStored = 1;
    uint   holdMask = 0u;
    float  holdBlend = 0.0f;
#endif
#ifdef LIGHTS_CLIP_RULE
    bool   lightsFloor = false;
    float  lightsTitle = 0.0f;
#endif
    float  blendFactor = 0.0f;
    float  specHistFactor = 1.0f;
    int    effHistCount = 1;
    float  negMaxPrevDepth = asfloat(0x80000000u);
    float  prevExp = 0.0f;
#ifdef FAR_LEAF_PIXEL
    // What one pixel covers at this depth: the view ray's change over one row, times the depth. It follows the
    // render size and the zoom, so a zoomed view that shows single leaves again leaves this rule.
    float pixelSize = 2.0f * screenParams.w * length(float3(cam8.w, cam24.z, cam40.y)) * linearZ;
    uint  leafBit = matFlags & 8u;
    bool  thinCover = false;
    uint  farMask = 0u;
#endif

    bool reprojInBounds = (enableReproj != 0u) &
        (abs(mad(prevUV.x, 2.0f, -1.0f)) < 1.0f) &
        (abs(mad(prevUV.y, -2.0f, 1.0f)) < 1.0f);

    if (reprojInBounds)
    {
        Texture2D<float4> prevDepthTex = ResourceDescriptorHeap[min(tab1_032.x, NULL_VIEW_SLOT)];
        Texture2D<float4> prevNormTex  = ResourceDescriptorHeap[min(tab1_384.z, NULL_VIEW_SLOT)];
        Texture2D<float4> prevMetaTex  = ResourceDescriptorHeap[min(tab1_128.x, NULL_VIEW_SLOT)];

        float4 gPrevDepth = abs(prevDepthTex.GatherRed(s0, gatherUV));
        float4 gPrevNormX = prevNormTex.GatherRed(s0, gatherUV);
        float4 gPrevNormY = prevNormTex.GatherGreen(s0, gatherUV);
        uint4  gPrevMeta  = asuint(prevMetaTex.GatherRed(s0, gatherUV));

        // Reproject current position through previous view-projection to gauge parallax speed.
        uint cbPrevVPBase;
        ByteAddressBuffer cbPrevVP = open_cbv_word(tab1_768.w, cbPrevVPBase);
        float4 r0 = asfloat(cbPrevVP.Load4(min(cbPrevVPBase + 416u, RAW_MAX_OFFSET)));
        float4 r1 = asfloat(cbPrevVP.Load4(min(cbPrevVPBase + 432u, RAW_MAX_OFFSET)));
        float4 r2 = asfloat(cbPrevVP.Load4(min(cbPrevVPBase + 448u, RAW_MAX_OFFSET)));
        float4 r3 = asfloat(cbPrevVP.Load4(min(cbPrevVPBase + 464u, RAW_MAX_OFFSET)));

        float3 clipXYW = pos.x * r0.xyw + pos.y * r1.xyw + pos.z * r2.xyw + r3.xyw;
        float2 clipNdc = clipXYW.xy / clipXYW.z;
        float du = mad(-0.5f, clipNdc.x, prevUV.x - 0.5f);
        float dv = prevUV.y - mad(clipNdc.y, -0.5f, 0.5f);
        float uvDiff = sqrt(du * du + dv * dv);
        float motionFactor = saturate(999.999939f * uvDiff);
        float normalMotionTerm = saturate(250.0f * uvDiff);
#if STEADY_FRAMES > 0
        // A leaf by its sway in thousandths of the screen's height (see STEADY_MOTION above); never stricter than
        // motionFactor.
        float swayRows = length(float2(du, dv) * screenParams.xy) * screenParams.w;
        float steadyMotion = select((matFlags & 8u) != 0u,
                                    min(motionFactor, saturate(swayRows * (1000.0f / LEAF_SWAY))), motionFactor);
#endif
#ifdef HOLD_RULE
        // The view rests on this pixel: by the camera's matrices its point lay within HOLD_VIEW pixels of it in the
        // last frame, and the motion vector puts it within HOLD_OWN pixels of where the matrices do.
        float2 viewStep = (float2(mad(0.5f, clipNdc.x, 0.5f), mad(clipNdc.y, -0.5f, 0.5f)) - uv) * screenParams.xy;
        float2 ownStep = float2(du, dv) * screenParams.xy;
#if HOLD_MOVING
        holdRests = dot(viewStep, viewStep) < HOLD_VIEW * HOLD_VIEW;
        held = holdSide & (dot(ownStep, ownStep) < HOLD_OWN * HOLD_OWN);
        holdShift = select(holdRests, int2(0, 0), int2(round(prevPixF - pixF)));
#else
        held = holdSide & (dot(viewStep, viewStep) < HOLD_VIEW * HOLD_VIEW) & (dot(ownStep, ownStep) < HOLD_OWN * HOLD_OWN);
#endif
#if HOLD_BESIDE > 0
        [branch]
        if (held & ((matFlags & 8u) == 0u))
        {
            // (a metre in pixels: the view ray's change over one row, times the depth, is what one pixel covers)
            float covers = 2.0f * screenParams.w * length(float3(cam8.w, cam24.z, cam40.y)) * linearZ;
            beside = hold_beside(mvTex, depthTex, gbufMatTex, s0, int2(pix), int2(maxCoord), screenParams.zw, mvScale * screenParams.xy,
                                 viewStep, cam8.xy, linearZ, 1.0f / max(covers, 1.0e-5f));
        }
#endif
#endif

        float maxPrevDepth = max(max(gPrevDepth.w, gPrevDepth.z), max(gPrevDepth.x, gPrevDepth.y));
        negMaxPrevDepth = -maxPrevDepth;

        float2 cbMain256 = asfloat(cbMain.Load2(min(cbMainBase + 264u, RAW_MAX_OFFSET))); // +256 .zw
        float  depthRejSlow = asfloat(cbMain.Load(min(cbMainBase + 124u, RAW_MAX_OFFSET))); // +112 .w
        float  depthRejScale = select(motionFactor > 0.5f, cbMain256.x, depthRejSlow);
        float  depthBias = cbMain256.y;

        uint3 cbMain128 = cbMain.Load3(min(cbMainBase + 132u, RAW_MAX_OFFSET)); // +128 .yzw
        int   maxHistA = asint(cbMain128.x);
        int   maxHistB = asint(cbMain128.y);
        float normalRejParam = asfloat(cbMain128.z);

        // Vectorized 4-tap bilateral reprojection weights (Gather order: .w=(0,0), .z=(1,0), .x=(0,1), .y=(1,1)).
        int2 basePos = int2(prevPixF);
        int2 maxCoordI = int2(maxCoord);
        bool x0Ok = (basePos.x >= 0) & (basePos.x < maxCoordI.x);
        bool x1Ok = ((basePos.x + 1) >= 0) & ((basePos.x + 1) < maxCoordI.x);
        bool y0Ok = (basePos.y >= 0) & (basePos.y < maxCoordI.y);
        bool y1Ok = ((basePos.y + 1) >= 0) & ((basePos.y + 1) < maxCoordI.y);
        bool4 tapValid = and(bool4(x0Ok & y1Ok, x1Ok & y1Ok, x1Ok & y0Ok, x0Ok & y0Ok), (gPrevDepth != 0.0f));

        float invSafeZ = 1.0f / max(9.99999975e-06f, linearZ);
        float4 dz = gPrevDepth - linearZ;
        float4 relDz = min(abs(dz), abs(dz + depthBias)) * invSafeZ;
        uint4  tapClass = gPrevMeta >> 6u;
        float4 tapRough2 = (float4)((gPrevMeta >> 4u) & 3u) * 0.333333343f;
        float4 tapHist = (float4)(gPrevMeta & 15u);

        float4 disocc = select(tapClass == surfaceClass, saturate(relDz * depthRejScale), 1.0f);
        float accNormalConf = 0.0f;

        if (normalRejParam > 0.0f)
        {
            float4 ex = mad(gPrevNormX, 2.0f, -1.0f);
            float4 ey = mad(gPrevNormY, 2.0f, -1.0f);
            float4 nz = 1.0f - abs(ex) - abs(ey);
            float4 t  = saturate(-nz);
            float4 ox = ex + select(ex >= 0.0f, -t, t);
            float4 oy = ey + select(ey >= 0.0f, -t, t);
            float4 invL = rsqrt(ox * ox + oy * oy + nz * nz);
            float4 ndot = (ox * N.x + oy * N.y + nz * N.z) * invL;
            disocc = select(ndot < 0.75f, 1.0f, disocc);
#ifdef FAR_LEAF_PIXEL
            // Far cover without the leaf mark (whether the cards far trees are drawn as carry it is not known): two
            // or more of the four pixels around this one in the last frame face elsewhere, which is rare on a wall or
            // a road.
            thinCover = !isMat1Or2 & (dot(select(tapValid & (ndot < 0.75f), 1.0f, 0.0f), 1.0f) >= 2.0f);
#endif

            float normalMotionScale = normalRejParam * normalMotionTerm;
            float4 nConf = select(tapValid, saturate(100.0f * ((0.00999999978f - normalMotionScale) + ndot)), 0.0f);
            float maxNConf = max(max(nConf.x, nConf.y), max(nConf.z, nConf.w));
            accNormalConf = select((surfaceClass - 1u) < 2u, maxNConf, select(any(tapValid), 1.0f, 0.0f));
        }

        float2 f = frac(prevPixF);
        float2 omf = 1.0f - f;
        float4 bilinW = float4(omf.x * f.y, f.x * f.y, f.x * omf.y, omf.x * omf.y);
        reprojW = select(tapValid, bilinW * (1.0f - disocc), 0.0f);

        float wSum = reprojW.x + reprojW.y + reprojW.z + reprojW.w;
#if STEADY_FRAMES > 0
        // None of the four taps is this surface: the pixels around them are looked through
        // (steady_search). The one found stands in for the taps: the gathers below move to it with
        // all their weight on it, so the diffuse, specular and translucent histories and the
        // history's length are all that pixel's own.
        bool searched = false;
        // Not while the view moves on (driving): the road a car has just uncovered would take
        // the history of the shade beside it, and the shade would trail behind the car.
#ifdef HOLD_RULE
        // Under the hold the like pixels of all four quarters stand in for the taps (hold_search): the gathers below
        // read these four pixels, weighed by their scores.
        [branch]
#if HOLD_MOVING
        if (held & holdRests & (wSum <= 0.0f) & (normalRejParam > 0.0f))
#else
        if (held & (wSum <= 0.0f) & (normalRejParam > 0.0f))
#endif
        {
            float4 foundW;
            float4 foundRelDz;
            float4 foundNdot;
            uint4  foundMeta;
            if (hold_search(prevDepthTex, prevNormTex, prevMetaTex, basePos, prevPixF, maxCoordI, linearZ, N, surfaceClass,
                            depthRejScale, depthBias, holdX, holdY, foundW, foundRelDz, foundNdot, foundMeta))
            {
                holdSpread = true;
                reprojW = foundW;
                wSum = foundW.x + foundW.y + foundW.z + foundW.w;
                relDz = foundRelDz;
                tapHist = (float4)(foundMeta & 15u);
                tapRough2 = (float4)((foundMeta >> 4u) & 3u) * 0.333333343f;
                float4 foundNConf = select(foundW > 0.0f,
                                           saturate(100.0f * ((0.00999999978f - normalRejParam * normalMotionTerm) + foundNdot)), 0.0f);
                accNormalConf = select((surfaceClass - 1u) < 2u,
                                       max(max(foundNConf.x, foundNConf.y), max(foundNConf.z, foundNConf.w)), 1.0f);
                negMaxPrevDepth = min(negMaxPrevDepth, -1.0f);
            }
        }
        [branch]
#if HOLD_MOVING
        if (!(held & holdRests) & (wSum <= 0.0f) & (normalRejParam > 0.0f) & (STEADY_MOTION < STEADY_STILL))
#else
        if (!held & (wSum <= 0.0f) & (normalRejParam > 0.0f) & (STEADY_MOTION < STEADY_STILL))
#endif
#else
        [branch]
        if ((wSum <= 0.0f) & (normalRejParam > 0.0f) & (STEADY_MOTION < STEADY_STILL))
#endif
        {
            int2  foundAt;
            float foundRelDz;
            float foundNdot;
            uint  foundMeta;
            searched = steady_search(prevDepthTex, prevNormTex, prevMetaTex, basePos, prevPixF, maxCoordI, linearZ, N, surfaceClass,
                                     depthRejScale, depthBias, foundAt, foundRelDz, foundNdot, foundMeta);
            if (searched)
            {
                gatherUV = (float2(foundAt) + 1.0f) * screenParams.zw;
                reprojW = float4(0.0f, 0.0f, 0.0f, 1.0f);
                wSum = 1.0f;
                relDz = foundRelDz;
                tapHist = (float)(foundMeta & 15u);
                tapRough2 = (float)((foundMeta >> 4u) & 3u) * 0.333333343f;
                float foundNConf = saturate(100.0f * ((0.00999999978f - normalRejParam * normalMotionTerm) + foundNdot));
                accNormalConf = select((surfaceClass - 1u) < 2u, foundNConf, 1.0f);
                // (only its direction is used, by the view alignment below: never a zero length)
                negMaxPrevDepth = min(negMaxPrevDepth, -1.0f);
            }
        }
#endif
#ifdef GLOSS_RULE
        // For the glossy light's own rule (section 7): a history is there and the surface holds still.
        glossStill = (wSum > 0.0f) & (STEADY_MOTION < STEADY_STILL);
        glossFound = searched;
#endif
        if (wSum > 0.0f)
        {
            float invWSum = 1.0f / wSum;
            reprojW *= invWSum;

            float histSum = dot(reprojW, tapHist);
            int histCount = (int)mad(histSum, 1.0f, 0.5f) + 1;
#ifdef HOLD_RULE
            // A count cannot be averaged over the four pixels: the one with the most weight gives it.
            float  topW = max(max(reprojW.x, reprojW.y), max(reprojW.z, reprojW.w));
            int    holdTop = (int)select(reprojW.w == topW, tapHist.w,
                                  select(reprojW.z == topW, tapHist.z, select(reprojW.x == topW, tapHist.x, tapHist.y)));
            histCount = select(holdSide, select(holdTop + 1 >= HOLD_WHOLE, HOLD_COUNT, holdTop + 1), histCount);
#endif

            float4 depthPenalty = mad(-0.5f * saturate(64.0f * relDz), motionFactor, 1.0f);
            float reprojConf = dot(reprojW, depthPenalty) * accNormalConf;

            // Load previous exposure, previous diffuse history, and half-res bilateral AO.
            uint prevExpBase;
            ByteAddressBuffer prevExpBuf = open_raw_word(table_word_at(t0Base, 1216u), prevExpBase);
            prevExp = asfloat(prevExpBuf.Load(raw_off(prevExpBase, 0u)));

            Texture2D<float4> prevDiffTex = ResourceDescriptorHeap[min(tab1_256.y, NULL_VIEW_SLOT)];
#ifdef HOLD_RULE
            float4 gDiffR;
            float4 gDiffG;
            float4 gDiffB;
            hold_taps(prevDiffTex, gatherUV, holdSpread, holdX, holdY, gDiffR, gDiffG, gDiffB);
#else
            float4 gDiffR = prevDiffTex.GatherRed(s1, gatherUV);
            float4 gDiffG = prevDiffTex.GatherGreen(s1, gatherUV);
            float4 gDiffB = prevDiffTex.GatherBlue(s1, gatherUV);
#endif
            float3 prevDiff = weighted_gather_rgb(reprojW, gDiffR, gDiffG, gDiffB) * prevExp;

            float3 cbMain512 = asfloat(cbMain.Load3(min(cbMainBase + 512u, RAW_MAX_OFFSET)));
            float  useRoughDisocc = asfloat(cbMain.Load(min(cbMainBase + 220u, RAW_MAX_OFFSET))); // +208 .w
            float  specHistScale  = asfloat(cbMain.Load(min(cbMainBase + 488u, RAW_MAX_OFFSET))); // +480 .z

            float conf = reprojConf;
            if (((matFlags & 23u) != 3u) & (useRoughDisocc > 0.0f) & !roughBit7 & (matId3 != 5u))
            {
                Texture2D<float4> halfDepthAoTex = ResourceDescriptorHeap[min(tab1_128.w, NULL_VIEW_SLOT)];
                float4 gHalfZ = halfDepthAoTex.GatherGreen(s1, uv);
                float2 halfF = frac(mad(cbMain512.xy, uv, -0.5f));
                float2 halfOmf = 1.0f - halfF;
                float invSafeZ2 = 1.0f / max(0.00100000005f, linearZ);

                float4 halfPass = select(abs(gHalfZ - linearZ) * invSafeZ2 < 0.0500000007f, 1.0f, 0.0f);
                float4 hw = halfPass * float4(
                    halfF.y * halfOmf.x,
                    halfF.x * halfF.y,
                    halfF.x * halfOmf.y,
                    halfOmf.x * halfOmf.y);

                float halfAo = 1.0f;
                if (any(hw > 0.0f))
                {
                    float4 gHalfAo = halfDepthAoTex.GatherRed(s1, uv);
                    halfAo = dot(gHalfAo, hw) / (hw.x + hw.y + hw.z + hw.w);
                }

                float ao1 = saturate(halfAo);
                float ao2 = ao1 * ao1;
                float ao4 = ao2 * ao2;
                float prevRough2 = dot(reprojW, tapRough2);
                float2 cbMain176 = asfloat(cbMain.Load2(min(cbMainBase + 184u, RAW_MAX_OFFSET))); // +176 .zw
                float invDenom = 1.0f / (cbMain176.x - cbMain176.y);
                invDenom = select(isinf(invDenom), abs(invDenom), invDenom);
                float roughRamp = saturate((abs(rough3 - prevRough2) - cbMain176.y) * invDenom);
                float roughMod = mad(cbMain512.z, rough3 - 1.0f, 1.0f);
                conf = (reprojConf * ao4) * roughRamp * roughMod;
            }

            float2 cbMain400 = asfloat(cbMain.Load2(min(cbMainBase + 400u, RAW_MAX_OFFSET)));
            float roughMod4 = select(isMat1Or2 & (cbMain400.x > 0.0f), mad(cbMain400.y, 1.0f - rough4, rough4), rough4);

            specHistFactor = specHistScale * roughMod4;
            effHistCount = min((int)max(1.0f, 16.0f * conf * specHistFactor), histCount);
#if STEADY_FRAMES > 0
            // Steadier indirect light: where the last frame reprojects onto this surface, at least
            // STEADY_FRAMES frames of it are kept (scaled by how well it reprojects, and never more
            // than the frames there are). The title's own rule leaves a frame or two beside vehicles
            // (probe responsiveness, occlusion change), and its one-sample gather shows as grain there.
            // On a surface that itself moves (a car), only STEADY_MOVING frames.
            int titleHist = effHistCount;
            float steadyFrames = lerp((float)STEADY_FRAMES, (float)STEADY_MOVING, saturate(STEADY_MOTION));
            int steady = (int)(steadyFrames * saturate(reprojConf));
            effHistCount = max(effHistCount, min(histCount, steady));
            // A history the search found is a pixel or two off: the floor's frames of it at most.
            effHistCount = select(searched, min(effHistCount, STEADY_FRAMES), effHistCount);
            // The floor holds only a history that still matches this frame's light. The title shortens
            // the history where the light changes, and on the road a moving car's shade has just left
            // the floor kept the old shade as a trail: the road is still while the car drives on, so
            // its own motion cannot tell this. Where the history lies outside the like pixels' gathers
            // around this one (their mean, give or take STEADY_CLIP of its standard errors), the title's own length
            // is used, with the history drawn into that range. A grainy gather has a wide spread, so
            // the grain the floor is for is not taken for a change.
            steadyBlended = true;
            float3 curUse = curDiff;
            float3 prevUse = prevDiff;
            bool floorUp = effHistCount > titleHist;
#ifdef FAR_LEAF_PIXEL
            bool   farLeaf = false;
            bool   farMean = false;
            float3 farUse = curDiff;
            [branch]
            if ((pixelSize > FAR_LEAF_PIXEL) & ((leafBit != 0u) | thinCover) & (STEADY_MOTION < STEADY_STILL))
            {
                float3 near;
                float3 mean;
                float3 spread;
                float  n;
                far_leaf_moments(curDiffTex, depthTex, gbufMatTex, int2(pix), int2(maxCoord), curDiff, linearZ, cam8.xy, surfaceClass, leafBit,
                                 expCur.x, near, mean, spread, n, farMask);
                farMean = true;
                farUse = steady_expand(near);
                // With too few like pixels to judge a change by, the floor's rule below stays.
                farLeaf = n >= STEADY_CLIP_MIN;
                if (farLeaf)
                {
                    float3 room = mad(FAR_LEAF_CLIP * rsqrt(n), spread, mad(FAR_LEAF_REL, mean, 9.99999975e-05f));
                    bool changed = any(abs(steady_comp(prevDiff) - mean) > room);
                    int kept = max(1, (int)mad((float)histCount, saturate(reprojConf), 0.5f));
                    effHistCount = select(changed, min(kept, max(STEADY_MOVING, kept - FAR_LEAF_STEP)), kept);
                    floorUp = false;
                }
            }
            [branch]
            if (!farLeaf & (floorUp | (effHistCount <= STEADY_FILL)))
#elif defined(HOLD_RULE)
            [branch]
            if (!held & (floorUp | (effHistCount <= STEADY_FILL)))
#else
            [branch]
            if (floorUp | (effHistCount <= STEADY_FILL))
#endif
            {
                float3 mean;
                float3 spread;
                float  n;
                steady_moments(curDiffTex, depthTex, gbufMatTex, int2(pix), int2(maxCoord), curDiff, linearZ, cam8.xy, surfaceClass, expCur.x,
                               mean, spread, n);
                float3 prevC = steady_comp(prevDiff);
                float3 room = mad(STEADY_CLIP * rsqrt(n), spread, mad(STEADY_CLIP_REL, mean, 9.99999975e-05f));
                if (floorUp & (n >= STEADY_CLIP_MIN) & any(abs(prevC - mean) > room))
                {
                    effHistCount = titleHist;
                    prevUse = steady_expand(clamp(prevC, mean - room, mean + room));
                }
                // With next to no history even so, the gather is averaged over its neighbours.
                if (effHistCount <= STEADY_FILL)
                {
                    curUse = steady_expand(mean);
                }
            }
#ifdef FAR_LEAF_PIXEL
            curUse = select(farMean, farUse, curUse);
#endif
#ifdef HOLD_RULE
            bool holdLong = false;
            [branch]
            if (held)
            {
                // A light that changes (see HOLD_FRAMES above): the like pixels' new light against their history.
                float3 mean;
                float3 spread;
                float3 nowMean;
                float3 histMean;
                float  n;
                hold_moments(curDiffTex, prevDiffTex, depthTex, gbufMatTex, prevDepthTex, int2(pix), int2(maxCoord), curDiff, prevDiff,
                             linearZ, cam8.xy, surfaceClass, expCur.x, prevExp,
#if HOLD_MOVING
                             holdShift,
#endif
                             mean, spread, nowMean, histMean, n, holdMask);
                float2 level = float2(dot(nowMean, LUMA_WEIGHTS), dot(histMean, LUMA_WEIGHTS));
                int    way = (n >= 2.0f) ? hold_way(level, HOLD_RATIO) : 0;
#if HOLD_LIGHTS
                [branch]
                if (way == 0)
                {
                    Texture2D<float4> flagsTex = ResourceDescriptorHeap[min(tab1_256.x, NULL_VIEW_SLOT)];
                    uint flags = asuint(flagsTex.Load(int3(pix, 0)).y);
                    bool lone = n < 2.0f;
                    [branch]
                    if (lone)
                    {
                        level = float2(hold_top(curDiffTex, int2(pix), int2(maxCoord), expCur.x), hold_level(prevDiff));
                        way = min(hold_way(level, HOLD_LONE), 0);
                    }
                    [branch]
                    if ((way == 0) & ((flags & 4u) != 0u) & (rough4 >= HOLD_GUARD))
                    {
                        Texture2D<float4> glossTex = ResourceDescriptorHeap[min(tab1_256.w, NULL_VIEW_SLOT)];
                        Texture2D<float4> glossWas = ResourceDescriptorHeap[min(tab1_128.y, NULL_VIEW_SLOT)];
#if HOLD_MOVING
                        level = hold_levels(glossTex, glossWas, int2(pix), int2(maxCoord), holdMask, expCur.x, prevExp, holdShift);
#else
                        level = hold_levels(glossTex, glossWas, int2(pix), int2(maxCoord), holdMask, expCur.x, prevExp);
#endif
                        level.x = lone ? hold_top(glossTex, int2(pix), int2(maxCoord), expCur.x) : level.x;
                        way = hold_way(level, lone ? HOLD_LONE : HOLD_RATIO_LIGHTS);
                        way = lone ? min(way, 0) : way;
                    }
                    [branch]
                    if ((way == 0) & ((flags & 8u) != 0u))
                    {
                        Texture2D<float4> transTex = ResourceDescriptorHeap[min(tab1_032.z, NULL_VIEW_SLOT)];
                        Texture2D<float4> transWas = ResourceDescriptorHeap[min(tab1_384.y, NULL_VIEW_SLOT)];
#if HOLD_MOVING
                        level = hold_levels(transTex, transWas, int2(pix), int2(maxCoord), holdMask, expCur.x, prevExp, holdShift);
#else
                        level = hold_levels(transTex, transWas, int2(pix), int2(maxCoord), holdMask, expCur.x, prevExp);
#endif
                        level.x = lone ? hold_top(transTex, int2(pix), int2(maxCoord), expCur.x) : level.x;
                        way = hold_way(level, lone ? HOLD_LONE : HOLD_RATIO_LIGHTS);
                        way = lone ? min(way, 0) : way;
                    }
                }
#endif
                bool  fails = way != 0;
                int   run = hold_run(holdTop);
                run = select(fails, run + way, run - sign(run));
                bool  whole = holdTop >= HOLD_WHOLE;
                bool  opened = whole & fails & ((run >= HOLD_UP) | (run <= -HOLD_DOWN));

                // The history's own length, whatever the title's rule made of it (at rest its cuts are the grain's).
                int left = select(level.y > HOLD_GONE * level.x, 1, HOLD_OPEN);
                effHistCount = clamp(select(opened, left, histCount), 1, HOLD_COUNT);
                holdStored = select(opened, left, select(whole, hold_store(run), min(holdTop + 1, HOLD_WHOLE)));
                holdStored = select((effHistCount < HOLD_WHOLE) & (holdStored > effHistCount), effHistCount, holdStored);
                effHistCount = select(beside, min(effHistCount, HOLD_BESIDE), effHistCount);
#if HOLD_MOVING
                // (only where the view moves: a history the nearest like pixel gave, a pixel or two off)
                effHistCount = select(searched, min(effHistCount, STEADY_FRAMES), effHistCount);
#endif
                holdStored = select(beside, min(holdStored, HOLD_BESIDE), holdStored);
                holdLong = effHistCount >= HOLD_COUNT;
                prevUse = prevDiff;
                // With next to no history the gather is averaged over its neighbours, as above.
                curUse = select(effHistCount <= STEADY_FILL, steady_expand(mean), curDiff);
            }
            else
            {
                holdStored = select(holdSide, min(effHistCount, HOLD_WHOLE), effHistCount);
            }
#endif
#endif
            int clampedHist = min(select(isMat1Or2, maxHistB, maxHistA), effHistCount);
            blendFactor = 1.0f - (1.0f / (float)clampedHist);
#ifdef LIGHTS_CLIP_RULE
            // Where the floor still stands outside the hold (the matte light's own test let it), the glossy and the
            // translucent light are put to their own test below; `lightsTitle` is what the title's length would keep.
#ifdef HOLD_RULE
            lightsFloor = !held & (effHistCount > titleHist);
#else
            lightsFloor = effHistCount > titleHist;
#endif
#if !LIGHTS_CLIP_LEAVES
            lightsFloor = lightsFloor & ((matFlags & 8u) == 0u);
#endif
            lightsTitle = 1.0f - 1.0f / (float)min(select(isMat1Or2, maxHistB, maxHistA), titleHist);
#endif
#ifdef HOLD_RULE
            // The half-size picture of section 9 keeps this length; the three lights of a whole history at rest are
            // blended over HOLD_FRAMES.
            holdBlend = blendFactor;
#if HOLD_MOVING
            blendFactor = select(holdLong, max(blendFactor, 1.0f - 1.0f / select(holdRests, (float)HOLD_FRAMES, (float)HOLD_MOVING_FRAMES)),
                                 blendFactor);
#else
            blendFactor = select(holdLong, max(blendFactor, 1.0f - 1.0f / (float)HOLD_FRAMES), blendFactor);
#endif
#endif
#if defined(FOLIAGE_FRAMES) && STEADY_FRAMES > 0
            // Lit foliage with its whole history, its own taps' (not the search's), under a still view: blended
            // over FOLIAGE_FRAMES frames (`foliage/`, LARP_GI_FOLIAGE_BLEND). A frond's gather is dark at most
            // pixels and very bright at a few, and the title's 15 frames still let that through as a pulse; a
            // moving view keeps the title's length.
            bool foliageHere = ((matFlags >> 3u) & 1u) != 0u;
            bool wholeHistory = clampedHist >= select(isMat1Or2, maxHistB, maxHistA);
#ifdef FAR_LEAF_PIXEL
            foliageHere = foliageHere & !farLeaf;
#endif
            blendFactor = select(foliageHere & wholeHistory & !searched & (STEADY_MOTION < STEADY_STILL),
                                 max(blendFactor, 1.0f - 1.0f / (float)FOLIAGE_FRAMES), blendFactor);
#endif
#if defined(STILL_FRAMES) && STEADY_FRAMES > 0
            // Any lit surface that has held a history for the floor's frames, its own taps', under a still view:
            // blended over STILL_FRAMES frames (`still/`, LARP_GI_STILL_BLEND). The title keeps 15 at the most, and
            // far fewer where ambient occlusion is strong (corners, under furniture), which shows its 8-frame
            // sampling on walls and floors under a lamp. Only while the history still lies among this frame's like
            // gathers (the floor's own test), so a light that changes or a shade that moves keeps the shorter blend.
#ifdef FAR_LEAF_PIXEL
            // Not on far leaves, whose own rule comes first: it already keeps the history longer and its guard shortens
            // it when the light changes, which a second, wider test here would undo while 8 frames are left.
            bool stillHere = !farLeaf;
#else
            const bool stillHere = true;
#endif
            [branch]
            if (stillHere & (clampedHist >= STEADY_FRAMES) & !searched & (STEADY_MOTION < STEADY_STILL))
            {
                float3 mean;
                float3 spread;
                float  n;
                steady_moments(curDiffTex, depthTex, gbufMatTex, int2(pix), int2(maxCoord), curDiff, linearZ, cam8.xy, surfaceClass, expCur.x,
                               mean, spread, n);
                float3 room = mad(STEADY_CLIP * rsqrt(n), spread, mad(STEADY_CLIP_REL, mean, 9.99999975e-05f));
                if ((n >= STEADY_CLIP_MIN) & all(abs(steady_comp(prevUse) - mean) <= room))
                {
                    blendFactor = max(blendFactor, 1.0f - 1.0f / (float)STILL_FRAMES);
                }
            }
#endif

            // Perceptually compressed HDR temporal blend for diffuse GI.
#if STEADY_FRAMES > 0
            float3 prevComp = select(prevUse  > 1.0f, sqrt(prevUse),  prevUse);
            float3 curComp  = select(curUse   > 1.0f, sqrt(curUse),   curUse);
#else
            float3 prevComp = select(prevDiff > 1.0f, sqrt(prevDiff), prevDiff);
            float3 curComp  = select(curDiff  > 1.0f, sqrt(curDiff),  curDiff);
#endif
#ifdef FAR_LEAF_PIXEL
            // Only the diffuse light, which the guard watches, is blended over the longer time; the glossy and the
            // translucent light below keep the title's longest history.
            bool   farWhole = farLeaf & (clampedHist >= min(FAR_LEAF_WHOLE, select(isMat1Or2, maxHistB, maxHistA)));
            float  diffBlend = select(farWhole, max(blendFactor, 1.0f - 1.0f / (float)FAR_LEAF_FRAMES), blendFactor);
            float3 blended  = lerp(curComp, prevComp, diffBlend);
#else
            float3 blended  = lerp(curComp, prevComp, blendFactor);
#endif
            diffOut = select(blended > 1.0f, blended * blended, blended);
        }
    }

#if STEADY_FRAMES > 0
    // No history at all (off screen last frame, or just uncovered): the same average.
    [branch]
    if (!steadyBlended)
    {
        diffOut = steady_fill(curDiffTex, depthTex, gbufMatTex, int2(pix), int2(maxCoord), curDiff, linearZ, cam8.xy, surfaceClass, expCur.x);
    }
#endif

    // 6. Store diffuse GI, signed linear depth, octahedral normal, and packed history metadata.
    float3 diffFinal = diffOut * expCur.y;
    Texture2D<float4> giFlagsTex = ResourceDescriptorHeap[min(tab1_256.x, NULL_VIEW_SLOT)];
    uint giFlags = asuint(giFlagsTex.Load(int3(pix, 0)).y);
    bool hasSpec  = ((giFlags >> 2u) & 1u) != 0u;
    bool hasTrans = (giFlags & 8u) != 0u;

    if (packFlag != 0u)
    {
        RWTexture2D<float4> outDiffP = ResourceDescriptorHeap[min(tab1_640.w, NULL_VIEW_SLOT)];
#if defined(HOLD_RULE) && HOLD_ROUND
        // Where held: up or down by the remainder, so that a move of less than half a step a frame is not lost.
        outDiffP[pix] = asfloat(select(held, pack_rgb9e5_dice(diffFinal, hold_dice(uint2(pix), curDiff, linearZ)),
                                       pack_rgb9e5(diffFinal))).xxxx;
#else
        outDiffP[pix] = asfloat(pack_rgb9e5(diffFinal)).xxxx;
#endif
    }
    else
    {
        RWTexture2D<float4> outDiffU = ResourceDescriptorHeap[min(tab1_640.z, NULL_VIEW_SLOT)];
        outDiffU[pix] = float4(diffFinal, 0.0f);
    }

    RWTexture2D<float4> outLinearDepth = ResourceDescriptorHeap[min(tab1_512.x, NULL_VIEW_SLOT)];
    RWTexture2D<float4> outMeta        = ResourceDescriptorHeap[min(tab1_512.y, NULL_VIEW_SLOT)];
    RWTexture2D<float4> outNormalOct   = ResourceDescriptorHeap[min(tab1_512.z, NULL_VIEW_SLOT)];

    outLinearDepth[pix] = select(hasSpec, -linearZ, linearZ).xxxx;
    outNormalOct[pix]   = float4(encode_oct_unorm(N), 0.0f, 0.0f);

    uint rough2Packed = (uint)(0.428571463f * (float)roughBits3);
#ifdef HOLD_RULE
    uint metaWord = (surfaceClass << 6u) | (rough2Packed << 4u) | (uint)clamp(holdStored, 1, 15);
#else
    uint metaWord = (surfaceClass << 6u) | (rough2Packed << 4u) | (uint)min(15, effHistCount);
#endif
    outMeta[pix] = asfloat(metaWord).xxxx;

    // Lazily compute shared tonemap parameters and view-ray alignment only when needed.
    uint cbTonemapBase;
    ByteAddressBuffer cbTonemap = open_cbv_word(table_word_at(t0Base, 3840u), cbTonemapBase);
    uint packSpecFlag = cbTonemap.Load(min(cbTonemapBase + 672u, RAW_MAX_OFFSET));

    float tonemapScale = 0.0f;
    float viewAlign = 0.0f;
#if defined(HOLD_RULE) && HOLD_MOVING
    // How far the view turned around this point since the last frame, in radians.
    float viewTurn = 1.0f;
#endif
#ifdef GLOSS_RULE
    bool glossHere = hasSpec & glossStill & (rough4 >= GLOSS_ROUGH);
#if GLOSS_SIDE == 1
    glossHere = glossHere & (pixF.x < 0.5f * screenParams.x);
#elif GLOSS_SIDE == 2
    glossHere = glossHere & (pixF.x >= 0.5f * screenParams.x);
#endif
#ifdef GLOSS_ALWAYS
    bool specHistory = (blendFactor > 0.0f) | glossHere;
#else
    bool specHistory = blendFactor > 0.0f;
#endif
#endif
    if (hasSpec | (hasTrans & (blendFactor > 0.0f)))
    {
        Texture2D<float4> expLutTex = ResourceDescriptorHeap[min(table_word_at(t0Base, 2560u), NULL_VIEW_SLOT)];
        tonemapScale = asfloat(cbTonemap.Load(min(cbTonemapBase + 144u, RAW_MAX_OFFSET))) * expLutTex.Load(int3(0, 0, 0)).x;

#ifdef GLOSS_RULE
        if (specHistory)
#else
        if (blendFactor > 0.0f)
#endif
        {
            float3 pr0 = asfloat(cbMain.Load3(min(cbMainBase + 336u, RAW_MAX_OFFSET)));
            float3 pr1 = asfloat(cbMain.Load3(min(cbMainBase + 352u, RAW_MAX_OFFSET)));
            float3 pr2 = asfloat(cbMain.Load3(min(cbMainBase + 368u, RAW_MAX_OFFSET)));
            float2 prevNdc = float2(mad(prevUV.x, 2.0f, -1.0f), mad(prevUV.y, -2.0f, 1.0f));
            float3 prevRay = float3(
                mad(pr0.x, prevNdc.x, mad(pr0.y, prevNdc.y, pr0.z)),
                mad(pr1.x, prevNdc.x, mad(pr1.y, prevNdc.y, pr1.z)),
                mad(pr2.x, prevNdc.x, mad(pr2.y, prevNdc.y, pr2.z)));
            float3 prevDir = normalize(prevRay * negMaxPrevDepth);
            float3 curDir  = normalize(pos);
            viewAlign = saturate((-dot(curDir, prevDir) - 0.995000005f) * 200.000198f);
#if defined(HOLD_RULE) && HOLD_MOVING
            viewTurn = length(curDir + prevDir);
#endif
        }
    }

    // 7. Specular GI temporal accumulation.
    if (hasSpec)
    {
        Texture2D<float4> curSpecTex = ResourceDescriptorHeap[min(tab1_256.w, NULL_VIEW_SLOT)];
        float3 curSpec = curSpecTex.Load(int3(pix, 0)).xyz * expCur.x;
        float3 tmSpec  = tonemap_fwd(curSpec, tonemapScale);
#ifdef FAR_LEAF_PIXEL
        [branch]
        if (farMask != 0u)
        {
            tmSpec = far_leaf_mean(curSpecTex, int2(pix), int2(maxCoord), curSpec, farMask, expCur.x, tonemapScale);
        }
#endif

#ifdef GLOSS_RULE
        [branch]
        if (glossHere & (effHistCount <= STEADY_FILL))
        {
            tmSpec = gloss_fill(curSpecTex, depthTex, gbufMatTex, int2(pix), int2(maxCoord), tmSpec, linearZ, cam8.xy, surfaceClass,
                                expCur.x, tonemapScale);
        }
        if (specHistory)
#else
#ifdef HOLD_RULE
        // Under the hold, on a wide lobe: the like neighbours' mean while the history is short, as the matte light.
        bool holdGloss = held & (rough4 >= HOLD_GUARD);
        [branch]
        if (holdGloss & (effHistCount <= STEADY_FILL) & (holdMask != 0u))
        {
            tmSpec = hold_fill(curSpecTex, int2(pix), int2(maxCoord), tmSpec, holdMask, expCur.x, tonemapScale);
        }
#endif
        if (blendFactor > 0.0f)
#endif
        {
            Texture2D<float4> prevSpecTex = ResourceDescriptorHeap[min(tab1_128.y, NULL_VIEW_SLOT)];
#ifdef HOLD_RULE
            float4 gSpecR;
            float4 gSpecG;
            float4 gSpecB;
            hold_taps(prevSpecTex, gatherUV, holdSpread, holdX, holdY, gSpecR, gSpecG, gSpecB);
#else
            float4 gSpecR = prevSpecTex.GatherRed(s1, gatherUV);
            float4 gSpecG = prevSpecTex.GatherGreen(s1, gatherUV);
            float4 gSpecB = prevSpecTex.GatherBlue(s1, gatherUV);
#endif
            float3 prevSpec = weighted_gather_rgb(reprojW, gSpecR, gSpecG, gSpecB) * prevExp;
            float3 tmPrevSpec = tonemap_fwd(prevSpec, tonemapScale);
#ifdef LIGHTS_CLIP_RULE
            bool specCut = false;
            [branch]
            if (lightsFloor)
            {
                specCut = lights_cut(curSpecTex, depthTex, gbufMatTex, int2(pix), int2(maxCoord), tmSpec, linearZ, cam8.xy, surfaceClass,
                                     expCur.x, tonemapScale, tmPrevSpec);
            }
#endif
#ifdef GLOSS_RULE
            float specKeep = (blendFactor * specHistFactor) * viewAlign;
#ifdef GLOSS_ALWAYS
            float glossKeep = 1.0f - 1.0f / (float)GLOSS_FRAMES;
            specKeep = select(glossHere, max(specKeep, glossKeep * viewAlign), specKeep);
#else
            // Twice the diffuse's frames: 1 - 1 / (2 n) with blendFactor = 1 - 1 / n.
            float glossKeep = 1.0f - max(0.5f * (1.0f - blendFactor), 1.0f / (float)GLOSS_FRAMES);
            specKeep = select(glossHere & !glossFound, max(specKeep, glossKeep * viewAlign), specKeep);
#endif
            tmSpec = lerp(tmSpec, tmPrevSpec, specKeep);
#elif defined(HOLD_RULE)
            // The matte light's own length, not cut by the title's factor for the glossy history.
            float specKeep = (holdBlend * specHistFactor) * viewAlign;
#ifdef LIGHTS_CLIP_RULE
            specKeep = select(specCut, (lightsTitle * specHistFactor) * viewAlign, specKeep);
#endif
#if HOLD_MOVING
            // Under a wide lobe as long as the matte light, else until the view has turned by HOLD_LAG.
            float glossFrames = clamp(HOLD_LAG / max(viewTurn, 0.0000099999997f), 1.0f, (float)HOLD_MOVING_FRAMES);
            float glossKeep = select(rough4 >= HOLD_ROUGH, blendFactor, min(blendFactor, 1.0f - 1.0f / glossFrames));
            specKeep = select(holdGloss, max(specKeep, glossKeep * viewAlign), specKeep);
            tmSpec = lerp(tmSpec, tmPrevSpec, specKeep);
#else
            tmSpec = lerp(tmSpec, tmPrevSpec, select(holdGloss, max(specKeep, blendFactor * viewAlign), specKeep));
#endif
#elif defined(LIGHTS_CLIP_RULE)
            tmSpec = lerp(tmSpec, tmPrevSpec, (select(specCut, lightsTitle, blendFactor) * specHistFactor) * viewAlign);
#else
            tmSpec = lerp(tmSpec, tmPrevSpec, (blendFactor * specHistFactor) * viewAlign);
#endif
        }

        float3 specFinal = tonemap_inv(tmSpec, tonemapScale) * expCur.y;
#if defined(HOLD_RULE) && HOLD_ROUND
        // Where the glossy light is held: onto the 11/11/10-bit copy's grid by the remainder. The copy is what comes
        // back as next frame's history, and its own conversion would cut the value off downward every frame.
        specFinal = select(holdGloss, hold_round_copy(specFinal, hold_dice(uint2(pix), curSpec, linearZ)), specFinal);
#endif

        if (packSpecFlag != 0u)
        {
            RWTexture2D<float4> outSpec2P = ResourceDescriptorHeap[min(tab1_512.w, NULL_VIEW_SLOT)];
            outSpec2P[pix] = asfloat(pack_rgb9e5(specFinal)).xxxx;
        }
        else
        {
            RWTexture2D<float4> outSpec2U = ResourceDescriptorHeap[min(tab1_768.y, NULL_VIEW_SLOT)];
            outSpec2U[pix] = float4(specFinal, 0.0f);
        }

        RWTexture2D<float4> outSpecAlways = ResourceDescriptorHeap[min(tab1_768.x, NULL_VIEW_SLOT)];
        outSpecAlways[pix] = float4(specFinal, 0.0f);
    }

    // 8. Secondary specular / translucent GI temporal accumulation.
    float3 transFinal = 0.0f;
#if defined(HOLD_RULE) && HOLD_ROUND
    float  transDice = 0.5f;
#endif
    if (hasTrans)
    {
        Texture2D<float4> curTransTex = ResourceDescriptorHeap[min(tab1_032.z, NULL_VIEW_SLOT)];
        float3 transVal = curTransTex.Load(int3(pix, 0)).xyz * expCur.x;
#if defined(HOLD_RULE) && HOLD_ROUND
        transDice = hold_dice(uint2(pix), transVal, linearZ);
#endif

#ifdef FAR_LEAF_PIXEL
        [branch]
        if ((farMask != 0u) & (blendFactor > 0.0f))
        {
            transVal = tonemap_inv(far_leaf_mean(curTransTex, int2(pix), int2(maxCoord), transVal, farMask, expCur.x, tonemapScale), tonemapScale);
        }
#endif
#ifdef HOLD_RULE
        [branch]
        if (held & (effHistCount <= STEADY_FILL) & (holdMask != 0u) & (blendFactor > 0.0f))
        {
            transVal = tonemap_inv(hold_fill(curTransTex, int2(pix), int2(maxCoord), tonemap_fwd(transVal, tonemapScale), holdMask,
                                             expCur.x, tonemapScale), tonemapScale);
        }
#endif
        if (blendFactor > 0.0f)
        {
            Texture2D<float4> prevTransTex = ResourceDescriptorHeap[min(tab1_384.y, NULL_VIEW_SLOT)];
#ifdef HOLD_RULE
            float4 gTR;
            float4 gTG;
            float4 gTB;
            hold_taps(prevTransTex, gatherUV, holdSpread, holdX, holdY, gTR, gTG, gTB);
#else
            float4 gTR = prevTransTex.GatherRed(s1, gatherUV);
            float4 gTG = prevTransTex.GatherGreen(s1, gatherUV);
            float4 gTB = prevTransTex.GatherBlue(s1, gatherUV);
#endif
            float4 tw = select((gTR + gTG + gTB) > 0.0f, reprojW, 0.0f);
            float twSum = tw.x + tw.y + tw.z + tw.w;
            if (twSum > 0.0f)
            {
                float3 prevTransRaw = weighted_gather_rgb(tw, gTR, gTG, gTB) / twSum;
                if (any(prevTransRaw > 0.0f))
                {
                    float3 tmTrans     = tonemap_fwd(transVal, tonemapScale);
                    float3 tmPrevTrans = tonemap_fwd(prevTransRaw * prevExp, tonemapScale);
#ifdef LIGHTS_CLIP_RULE
                    bool transCut = false;
                    [branch]
                    if (lightsFloor)
                    {
                        transCut = lights_cut(curTransTex, depthTex, gbufMatTex, int2(pix), int2(maxCoord), tmTrans, linearZ, cam8.xy,
                                              surfaceClass, expCur.x, tonemapScale, tmPrevTrans);
                    }
#endif
#ifdef HOLD_RULE
                    float transKeep = (holdBlend * specHistFactor) * viewAlign;
#ifdef LIGHTS_CLIP_RULE
                    transKeep = select(transCut, (lightsTitle * specHistFactor) * viewAlign, transKeep);
#endif
                    tmTrans = lerp(tmTrans, tmPrevTrans, select(held, max(transKeep, blendFactor * viewAlign), transKeep));
#elif defined(LIGHTS_CLIP_RULE)
                    tmTrans = lerp(tmTrans, tmPrevTrans, (select(transCut, lightsTitle, blendFactor) * specHistFactor) * viewAlign);
#else
                    tmTrans = lerp(tmTrans, tmPrevTrans, (blendFactor * specHistFactor) * viewAlign);
#endif
                    transVal = tonemap_inv(tmTrans, tonemapScale);
                }
            }
        }

        transFinal = transVal * expCur.y;
    }

    if (packSpecFlag != 0u)
    {
        RWTexture2D<float4> outSpecP = ResourceDescriptorHeap[min(tab1_640.x, NULL_VIEW_SLOT)];
#if defined(HOLD_RULE) && HOLD_ROUND
        // Where held: by the remainder, as the matte light.
        uint transPacked = select(held, pack_rgb9e5_dice(transFinal, transDice), pack_rgb9e5(transFinal));
        outSpecP[pix] = select(hasTrans, asfloat(transPacked).xxxx, 0.0f);
#else
        outSpecP[pix] = select(hasTrans, asfloat(pack_rgb9e5(transFinal)).xxxx, 0.0f);
#endif
    }
    else
    {
        RWTexture2D<float4> outSpecU = ResourceDescriptorHeap[min(tab1_640.y, NULL_VIEW_SLOT)];
        outSpecU[pix] = float4(transFinal, 0.0f);
    }

    // 9. Half-resolution 6-5-5 temporal accumulation (even pixels only).
    if (((pix.x | pix.y) & 1u) == 0u)
    {
        uint2 halfPix = pix >> 1u;
        Texture2D<float4> curHalfTex = ResourceDescriptorHeap[min(tab1_384.x, NULL_VIEW_SLOT)];
        uint cur16 = asuint(curHalfTex.Load(int3(halfPix, 0)).x);
        float3 c = float3(
            saturate((float)(cur16 & 63u) * 0.0158730168f),
            saturate((float)((cur16 >> 6u) & 31u) * 0.0322580636f),
            saturate((float)((cur16 >> 11u) & 31u) * 0.0322580636f));

        if ((saturate(prevUV.x) == prevUV.x) & (saturate(prevUV.y) == prevUV.y))
        {
            uint2 prevHalfPix = uint2(round(prevPixF * 0.5f));
            Texture2D<float4> prevHalfTex = ResourceDescriptorHeap[min(tab1_256.z, NULL_VIEW_SLOT)];
            uint prev16 = asuint(prevHalfTex.Load(int3(prevHalfPix, 0)).x);
            float3 p = float3(
                saturate((float)(prev16 & 63u) * 0.0158730168f),
                saturate((float)((prev16 >> 6u) & 31u) * 0.0322580636f),
                saturate((float)((prev16 >> 11u) & 31u) * 0.0322580636f));
#ifdef HOLD_RULE
            c = lerp(c, p, holdBlend);
#else
            c = lerp(c, p, blendFactor);
#endif
        }

        uint p0 = (uint)(63.0f * saturate(c.x));
        uint p1 = (uint)(31.0f * saturate(c.y));
        uint p2 = (uint)(31.0f * saturate(c.z));
        uint packed16 = p0 | (p1 << 6u) | (p2 << 11u);

        RWTexture2D<float4> outHalfTex = ResourceDescriptorHeap[min(tab1_768.z, NULL_VIEW_SLOT)];
        outHalfTex[halfPix] = asfloat(packed16).xxxx;
    }
}
