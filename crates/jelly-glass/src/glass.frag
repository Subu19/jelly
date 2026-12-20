// The glass lens. One draw covers shadow, lens, face, edge and light.
//
// Derived from rust-glass (see NOTICE), rewritten for GLSL ES 3.00.
//
// The surface is flat in the middle and curves down near its outline. A ray
// through the curved part is bent towards the middle, so pixels near the edge
// show the backdrop from further inside: compressed, and mirrored at the rim.
// Red bends more than blue.
//
// RUNG is defined by the loader: 0 full, 1 reduced, 2 single sample, 3 solid.
// Every rung but solid bends; solid never reads the backdrop.

precision highp float;
precision highp int;

in vec2 v_p;                    // position on the output, pixels, y down
out vec4 o_color;

uniform sampler2D u_backdrop;
uniform mat3 u_to_tex;          // output position -> backdrop pixel
uniform vec2 u_region;          // filled part of the backdrop texture
uniform vec2 u_tex_size;

const int MAX_SHAPES = 12; // as in element.rs
uniform int u_count;
uniform vec4 u_box[MAX_SHAPES];     // center, half size
uniform vec4 u_corner[MAX_SHAPES];  // corner radii, exponent, ripple
uniform vec4 u_unbend[MAX_SHAPES];  // inverse stretch: m00, m01, m11

uniform vec4 u_tint;
uniform vec4 u_s[8];
// The curved part cannot be wider than the piece of glass it is on, and the
// bend shrinks with it so small pieces keep the same look.
float fit = 1.0;
#define INNER_AMOUNT (u_s[0].x * max(fit, 0.35))
#define INNER_HEIGHT (u_s[0].y * fit)
#define OUTER_AMOUNT (u_s[0].z * fit)
#define OUTER_HEIGHT (u_s[0].w * fit)
#define DISPERSION u_s[1].x
#define BLUR u_s[1].y
#define OPACITY u_s[1].z
#define SATURATION u_s[1].w
#define FACE_LO u_s[2].x
#define FACE_HI u_s[2].y
#define RIM u_s[2].z
#define RIM_WIDTH u_s[2].w
#define RIM_BASE u_s[3].x
#define DARK_EDGE u_s[3].y
#define LIGHT_SPILL u_s[3].z
#define INNER_GLOW u_s[3].w
#define INNER_SHADOW u_s[4].x
#define DARKNESS u_s[4].y
#define FUSE u_s[4].z
#define SHADOW u_s[4].w
#define SHADOW_RADIUS u_s[5].x
#define SHADOW_Y u_s[5].y
#define SHADOW_TINT u_s[5].z
#define IRIS u_s[5].w
#define RIM_BLUR u_s[6].x
#define GLOW_AT u_s[6].yz           // where a press lit the glass
#define GLOW u_s[6].w
#define TILT u_s[7].x               // the highlights turned, in radians
uniform vec2 u_origin;          // middle of the whole element

const vec2 LIGHT = vec2(-0.5547, -0.8321);
// The brightest dark glass gets behind white words: about 4.5 : 1 for them,
// and 3 : 1 for the quieter ones.
const float LEGIBLE = 0.36;

// The colour a prism rim shows where the outline faces `n`: gold to the top
// left, rose to the right, blue below.
vec3 iris(vec2 n) {
    float t = fract(atan(n.y, n.x) / 6.2832 + 0.62) * 3.0;
    vec3 gold = vec3(1.0, 0.80, 0.50), rose = vec3(1.0, 0.55, 0.74), blue = vec3(0.52, 0.62, 1.0);
    return t < 1.0 ? mix(gold, rose, t) : t < 2.0 ? mix(rose, blue, t - 1.0) : mix(blue, gold, t - 2.0);
}

// Signed distance and outward normal of a rounded rectangle whose corners are
// a superellipse of exponent `n`. x = distance, yz = normal.
vec3 sd_squircle(vec2 p, vec2 hs, vec2 r_in, float n) {
    vec2 r = max(min(r_in, hs), vec2(0.001));
    vec2 s = vec2(p.x >= 0.0 ? 1.0 : -1.0, p.y >= 0.0 ? 1.0 : -1.0);
    vec2 q = abs(p) - (hs - r);
    if (q.x > 0.0 && q.y > 0.0) {
        vec2 u = q / r;
        if (n == 2.0) {
            // A round corner, as every circle has: the same without pow.
            float l2 = length(u);
            vec2 g2 = u / (max(l2, 1e-5) * r);
            float gl2 = max(length(g2), 1e-5);
            return vec3((l2 - 1.0) / gl2, s * g2 / gl2);
        }
        float l = pow(pow(u.x, n) + pow(u.y, n), 1.0 / n);
        float k = pow(l, 1.0 - n);
        vec2 g = vec2(pow(u.x, n - 1.0), pow(u.y, n - 1.0)) * k / r;
        float gl = max(length(g), 1e-5);
        return vec3((l - 1.0) / gl, s * g / gl);
    }
    vec2 e = q - r;
    return e.x > e.y ? vec3(e.x, s.x, 0.0) : vec3(e.y, 0.0, s.y);
}

// One shape, stretched and rippling.
vec3 shape(int i, vec2 p) {
    vec4 box = u_box[i];
    vec4 corner = u_corner[i];
    vec4 m = u_unbend[i];
    mat2 unbend = mat2(m.x, m.y, m.y, m.z);
    vec2 q = unbend * (p - box.xy);
    vec3 s = sd_squircle(q, box.zw, corner.xy, corner.z);
    vec2 g = unbend * s.yz;
    float len = max(length(g), 1e-4);
    float d = s.x / len;
    if (corner.w != 0.0) {
        vec2 a = normalize(q / box.zw + vec2(1e-5, 0.0));
        // cos(2a): the ends swell while the long sides pull in, and back.
        d -= corner.w * (a.x * a.x - a.y * a.y);
    }
    return vec3(d, g / len);
}

struct Field {
    float d;
    vec2 n;
    float hs;
};

// Smooth union, so nearby shapes merge like drops of liquid.
Field field(vec2 p) {
    vec3 s = shape(0, p);
    Field f = Field(s.x, s.yz, min(u_box[0].z, u_box[0].w));
    for (int i = 1; i < u_count; i++) {
        // Each shape may say how far it reaches; 0 means the element's.
        float k = max(u_unbend[i].w > 0.0 ? u_unbend[i].w : FUSE, 0.001);
        // A plain round shape further than its reach changes nothing here:
        // its weight below would be exactly 1. Drops and lobes mostly are.
        vec4 m = u_unbend[i];
        vec4 c = u_corner[i];
        if (m.x == 1.0 && m.y == 0.0 && m.z == 1.0 && c.w == 0.0 && c.z == 2.0) {
            vec2 r = min(c.xy, u_box[i].zw);
            float near = length(p - u_box[i].xy) - length(u_box[i].zw - r) - r.x;
            if (near - f.d >= k) {
                continue;
            }
        }
        vec3 b = shape(i, p);
        float t = clamp(0.5 + 0.5 * (b.x - f.d) / k, 0.0, 1.0);
        f.n = mix(b.yz, f.n, t);
        f.hs = mix(min(u_box[i].z, u_box[i].w), f.hs, t);
        f.d = mix(b.x, f.d, t) - k * t * (1.0 - t);
    }
    f.n /= max(length(f.n), 1e-4);
    return f;
}

// Profile of a quarter circle bevel: 1 at the rim, falling steeply to 0 at
// the end of the curved part.
float bevel(float t) {
    float u = 1.0 - clamp(t, 0.0, 1.0);
    return 1.0 - sqrt(max(1.0 - u * u, 0.0));
}

// Shift along the outward normal at `depth` pixels below the outline.
float lens(float depth) {
    return OUTER_AMOUNT * bevel(depth / max(OUTER_HEIGHT, 0.5))
        - INNER_AMOUNT * bevel(depth / max(INNER_HEIGHT, 0.5));
}

float gauss(float x) { return exp(-x * x); }
float luma(vec3 c) { return dot(c, vec3(0.2126, 0.7152, 0.0722)); }
vec3 vibrance(vec3 c, float s) { return max(mix(vec3(luma(c)), c, s), vec3(0.0)); }

vec2 backdrop_uv(vec2 p) {
    vec2 q = (u_to_tex * vec3(p, 1.0)).xy;
    return clamp(q, vec2(0.5), u_region - 0.5) / u_tex_size;
}

float blur_lod(float r) { return clamp(log2(1.0 + r * 0.75), 0.0, 5.0); }

#if RUNG == 0
// Bilinear lookups show the pixel grid of the small blur levels.
vec3 bicubic(vec2 uv, float lod) {
    vec2 dim = vec2(textureSize(u_backdrop, int(lod)));
    vec2 x = uv * dim - 0.5;
    vec2 f = fract(x);
    vec2 i = floor(x);
    vec2 w0 = (1.0 - f) * (1.0 - f) * (1.0 - f) / 6.0;
    vec2 w1 = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    vec2 w3 = f * f * f / 6.0;
    vec2 w2 = 1.0 - w0 - w1 - w3;
    vec2 g0 = w0 + w1;
    vec2 g1 = w2 + w3;
    vec2 h0 = (i - 0.5 + w1 / g0) / dim;
    vec2 h1 = (i + 1.5 + w3 / g1) / dim;
    vec3 a = textureLod(u_backdrop, vec2(h0.x, h0.y), lod).rgb;
    vec3 b = textureLod(u_backdrop, vec2(h1.x, h0.y), lod).rgb;
    vec3 c = textureLod(u_backdrop, vec2(h0.x, h1.y), lod).rgb;
    vec3 d = textureLod(u_backdrop, vec2(h1.x, h1.y), lod).rgb;
    return mix(mix(d, c, g0.x), mix(b, a, g0.x), g0.y);
}
#endif

// Backdrop at `p`, blurred with a radius of about `r` pixels.
vec3 sample_bg(vec2 p, float r) {
    vec2 uv = backdrop_uv(p);
    if (r < 0.35) {
        return textureLod(u_backdrop, uv, 0.0).rgb;
    }
    float lod = blur_lod(r);
#if RUNG == 0
    float l0 = floor(lod);
    vec3 a = l0 < 0.5 ? textureLod(u_backdrop, uv, 0.0).rgb : bicubic(uv, l0);
    if (lod - l0 < 0.02) {
        return a;
    }
    return mix(a, bicubic(uv, min(l0 + 1.0, 5.0)), lod - l0);
#else
    return textureLod(u_backdrop, uv, lod).rgb;
#endif
}

// For very soft lookups.
vec3 sample_wide(vec2 p, float r) {
    return textureLod(u_backdrop, backdrop_uv(p), blur_lod(r)).rgb;
}

vec4 shade(vec2 p) {
    Field f = field(p);
    fit = min(max(f.hs, 0.25) * 0.98 / max(u_s[0].y, 0.1), 1.0);
    float d = f.d;
    vec2 n = f.n;
    float cov = smoothstep(0.72, -0.72, d);

    // Shadow, under the glass and tinted by the light that passed through it.
    vec4 under = vec4(0.0);
    if (cov < 1.0 && SHADOW > 0.001) {
        float ds = field(p - vec2(0.0, SHADOW_Y)).d;
        float soft = 1.0 / (1.0 + exp(ds / (SHADOW_RADIUS * 0.38)));
        float contact = exp(-max(d, 0.0) / 1.2) * min(DARK_EDGE, 0.3) * 0.30;
        float a = clamp(SHADOW * soft + contact * OPACITY, 0.0, 1.0);
        vec3 rgb = vec3(0.0);
#if RUNG < 2
        if (SHADOW_TINT > 0.0 && a > 0.004) {
            vec2 q = p - n * (max(d, 0.0) + f.hs * 0.95);
            vec3 bg = vibrance(sample_wide(mix(q, u_origin, 0.55), max(f.hs * 1.6, 10.0)), 2.4);
            rgb = min(bg * bg * 1.05, vec3(1.0)) * SHADOW_TINT;
        }
#endif
        under = vec4(rgb * a, a);
    }
    if (cov <= 0.0) {
        return under;
    }

    float depth = max(-d, 0.0);
#if RUNG == 3
    float lit = RIM * (RIM_BASE + (1.0 - RIM_BASE) * abs(dot(n, LIGHT)));
    float edge = gauss((depth - RIM_WIDTH * 0.55) / (RIM_WIDTH * 0.68));
    float opaque = cov * u_tint.a * OPACITY;
    return vec4(mix(u_tint.rgb, vec3(1.0), lit * edge) * opaque, opaque) + under * (1.0 - opaque);
#else
    vec2 light = mat2(cos(TILT), sin(TILT), -sin(TILT), cos(TILT)) * LIGHT;
    float facing = dot(n, light);
    float near = max(facing, 0.0);
    float far = max(-facing, 0.0);

    // Lens. Dispersion flips on the far side, where light leaves the body.
    float shift = lens(depth);
    // The rim of real glass stays clearer than its body. A clearer rim
    // also stays clear deeper in, over the part that bends the most.
    float ground = smoothstep(0.0, max(INNER_HEIGHT, 1.0), depth);
    ground = pow(ground, 1.0 + 4.0 * max(0.45 - RIM_BLUR, 0.0));
    float blur = BLUR * mix(RIM_BLUR, 1.0, ground);
    vec3 c;
#if RUNG == 2
    c = sample_bg(p + n * shift, blur);
#else
    float dispersion = DISPERSION * mix(1.0, -0.55, smoothstep(0.0, 0.5, far));
    // How many backdrop pixels one screen pixel covers along the normal. Near
    // the rim this grows quickly, so those pixels are supersampled.
    float foot = abs(1.0 - lens(depth + 0.5) + lens(max(depth - 0.5, 0.0)));
    float spread = abs(shift * dispersion);
    // Sharp glass is supersampled where the bend squeezes the backdrop,
    // blurred glass is not. Near blur 3 both run and fade into each other,
    // or a clear rim on a frosted face would show a ring where it turns.
    bool squeezed = spread > 0.35 || foot > 1.3;
    float frost = squeezed ? smoothstep(2.5, 3.5, blur) : 1.0;
    vec3 sharp = vec3(0.0);
    if (frost < 1.0) {
        const int STEPS = RUNG == 0 ? 8 : 4;
        vec3 sum = vec3(0.0);
        vec3 wsum = vec3(0.0);
        float rr = max(blur < 1.2 ? 0.0 : blur, min(foot * 0.09, 2.0));
        for (int i = 0; i < STEPS; i++) {
            float t = (float(i) + 0.5) / float(STEPS);
            // Color and sub pixel depth run through different orders.
            float sub = (float((i * 5 + 2) % STEPS) + 0.5) / float(STEPS) - 0.5;
            vec3 w = max(vec3(1.0) - abs(vec3(t) - vec3(0.0, 0.5, 1.0)) * 1.9, vec3(0.0));
            float k = lens(max(depth + sub, 0.0)) * (1.0 + dispersion * (1.0 - 2.0 * t)) - sub;
            sum += sample_bg(p + n * k, rr) * w;
            wsum += w;
        }
        sharp = sum / wsum;
    }
    c = sharp;
    if (frost > 0.0) {
        blur = max(blur, min((foot - 1.0) * 0.4, 6.0));
        vec3 smooth_c;
        if (spread > 0.35) {
            smooth_c.r = sample_bg(p + n * shift * (1.0 + dispersion), blur).r;
            smooth_c.g = sample_bg(p + n * shift, blur).g;
            smooth_c.b = sample_bg(p + n * shift * (1.0 - dispersion), blur).b;
        } else {
            smooth_c = sample_bg(p + n * shift, blur);
        }
        c = mix(sharp, smooth_c, frost);
    }

    // Light from the wider surroundings spills onto the edge.
    float spill = LIGHT_SPILL * (1.0 - 0.5 * DARKNESS) * exp(-depth / max(INNER_HEIGHT * 0.8, 1.0));
    if (spill > 0.008) {
        vec2 q = p + n * (INNER_HEIGHT * 0.8 + 6.0);
        c = mix(c, vibrance(sample_wide(q, 14.0), 1.5), spill);
    }
#endif

    // Face: vibrancy, range compression, tint.
    c = vibrance(c, mix(1.0, SATURATION, OPACITY));
    float lo = mix(0.0, FACE_LO, OPACITY);
    float hi = mix(1.0, FACE_HI, OPACITY);
    float lum = luma(c);
    c = vec3(lo) + c * (hi - lo);
    // White words must read on any wallpaper: past a knee, dark glass dims
    // a bright backdrop hard and keeps its hue; a dark one is left alone.
    float face = luma(c);
    if (face > LEGIBLE) {
        float dimmed = LEGIBLE + (face - LEGIBLE) * 0.15;
        c *= mix(1.0, dimmed / face, DARKNESS * OPACITY);
    }
    if (u_tint.a > 0.0) {
        // Colored glass keeps its hue but follows the brightness behind it.
        vec3 toned = u_tint.rgb * (0.86 + 0.26 * lum) + vec3(0.05 * lum);
        c = mix(c, toned, u_tint.a * OPACITY);
    }

    // The near side gets a soft shade, the far side the light that was
    // focused through the body.
    float body = max(min(f.hs * 0.95, 34.0), 1.0);
    float e = 1.0 - smoothstep(0.0, body, depth);
    c *= 1.0 - INNER_SHADOW * e * e * near * OPACITY;
    c = mix(c, vec3(1.0), INNER_GLOW * e * e * far * OPACITY);

    // Dark line just inside the outline, in the color of the body behind it.
    float edge = gauss(max(depth - 0.18, 0.0) / 0.7);
    if (edge > 0.01 && DARK_EDGE > 0.0) {
#if RUNG == 2
        vec3 body_c = c * 0.6;
#else
        vec2 q = mix(p - n * f.hs, u_origin, 0.8);
        vec3 body_c = vibrance(sample_wide(q, max(f.hs * 0.85, 6.0)), 10.0);
#endif
        float k = DARK_EDGE * edge * OPACITY * (1.0 - 0.92 * smoothstep(0.1, 0.8, far));
        c = mix(c, body_c * 0.5, k);
    }
    // A soft band where the surface curves away, so the edge reads as the
    // body turning and not as a drawn outline.
    float band = 1.0 - smoothstep(0.0, max(min(INNER_HEIGHT * 0.55, f.hs * 0.5), 2.0), depth);
    c = mix(c, vec3(0.0), band * band * 0.23 * DARK_EDGE * (1.0 - DARKNESS) * OPACITY);

    // The rim that catches the light.
    float line = gauss((depth - RIM_WIDTH * 0.55) / (RIM_WIDTH * 0.68));
    float soft = exp(-depth / (RIM_WIDTH * 3.2));
    float profile = 0.55 * line + 0.45 * soft * (1.0 - 0.5 * DARKNESS);
    float halo = exp(-depth / 2.0) * min(INNER_GLOW * 2.4, 0.6) * smoothstep(0.0, 0.5, far);
    float dir = (1.0 - 0.9 * DARK_EDGE) * pow(near, 1.6) + pow(far, 1.2);
    float key = RIM_BASE + (1.0 - RIM_BASE) * min(dir, 1.0);
    vec3 rim_rgb = mix(vec3(1.0), min(vibrance(c, 1.4) * 1.5 + 0.15, vec3(1.0)), 0.25);
    rim_rgb = mix(rim_rgb, iris(n), IRIS);
    c = mix(c, rim_rgb, clamp(RIM * (key * profile + dir * halo), 0.0, 1.0) * OPACITY);

    // Light where a press fell, fading with the distance from it.
    if (GLOW > 0.0) {
        vec2 from = (p - GLOW_AT) / max(f.hs * 1.2, 1.0);
        c = mix(c, vec3(1.0), 0.3 * GLOW * exp(-dot(from, from)) * OPACITY);
    }

    float a = cov * smoothstep(0.0, 0.25, OPACITY);
    return vec4(clamp(c, 0.0, 1.0) * a, a) + under * (1.0 - a);
#endif
}

void main() {
    o_color = shade(v_p);
}
