//_DEFINES_

// Jelly's pointer. Every kind is a distance field around the hotspot, in
// pointer pixels (y down), so one kind melts into the next by mixing two.

precision highp float;
varying vec2 v_coords;
uniform vec2 size;
uniform float alpha;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

// Kind it comes from, kind it goes to, how far (0 to 1), its angle (radians).
uniform vec4 u_shape;
// The middle of the drop's belly, the press (0 to 1), and seconds, for the
// spinner.
uniform vec4 u_move;
uniform vec4 u_fill;
uniform vec4 u_edge;
uniform vec4 u_accent;
// Screen pixels per pointer pixel.
uniform float u_unit;
// Where the hotspot lies from the middle (screen pixels), the angle of the
// kind it comes from, and the belly's radius.
uniform vec4 u_place;

const float PI = 3.14159265;

vec2 turn(vec2 p, float a) {
    float c = cos(a), s = sin(a);
    return vec2(c * p.x + s * p.y, -s * p.x + c * p.y);
}

float seg(vec2 p, vec2 a, vec2 b, float r) {
    vec2 pa = p - a, ba = b - a;
    float h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h) - r;
}

float tri(vec2 p, vec2 a, vec2 b, vec2 c) {
    vec2 e0 = b - a, e1 = c - b, e2 = a - c;
    vec2 v0 = p - a, v1 = p - b, v2 = p - c;
    vec2 q0 = v0 - e0 * clamp(dot(v0, e0) / dot(e0, e0), 0.0, 1.0);
    vec2 q1 = v1 - e1 * clamp(dot(v1, e1) / dot(e1, e1), 0.0, 1.0);
    vec2 q2 = v2 - e2 * clamp(dot(v2, e2) / dot(e2, e2), 0.0, 1.0);
    float s = sign(e0.x * e2.y - e0.y * e2.x);
    vec2 d = min(min(vec2(dot(q0, q0), s * (v0.x * e0.y - v0.y * e0.x)),
                     vec2(dot(q1, q1), s * (v1.x * e1.y - v1.y * e1.x))),
                     vec2(dot(q2, q2), s * (v2.x * e2.y - v2.y * e2.x)));
    return -sqrt(d.x) * sign(d.y);
}

float join(float a, float b, float k) {
    float h = clamp(0.5 + 0.5 * (b - a) / k, 0.0, 1.0);
    return mix(b, a, h) - k * h * (1.0 - h);
}

float ring(vec2 p, float r, float w) {
    return abs(length(p) - r) - w;
}

// A ring with a gap, turning with time.
float spinner(vec2 p, float r, float w, float t) {
    p = turn(p, t * 5.0);
    float g = 0.75;
    if (abs(atan(p.y, p.x)) > PI - g) {
        vec2 end = r * vec2(cos(PI - g), sin(PI - g));
        return min(length(p - end), length(p - vec2(end.x, -end.y))) - w;
    }
    return ring(p, r, w);
}

// The middle of the tip's rounding and its radius, as in cursor.rs.
const vec2 TIP = vec2(0.6, 1.0);
const float TIP_ROUND = 0.9;

// The drop: its tip on the hotspot, widening into the belly, with a slight
// waist. Straight sides around two circles.
float drop(vec2 p) {
    vec2 way = u_move.xy - TIP;
    float h = length(way);
    vec2 dir = way / h;
    vec2 q = vec2(abs(dot(p - TIP, vec2(-dir.y, dir.x))), dot(p - TIP, dir));
    float t = clamp(q.y / h, 0.0, 1.0);
    float b = (TIP_ROUND - u_place.w) / h;
    float a = sqrt(max(1.0 - b * b, 0.0));
    float k = dot(q, vec2(-b, a));
    float d = k < 0.0 ? length(q) - TIP_ROUND
        : k > a * h ? length(q - vec2(0.0, h)) - u_place.w
        : dot(q, vec2(a, b)) - TIP_ROUND;
    return d + 2.4 * t * (1.0 - t) * (1.0 - t);
}

// Two heads on a line, along x.
float double_arrow(vec2 p) {
    float line = seg(p, vec2(-6.0, 0.0), vec2(6.0, 0.0), 1.2);
    vec2 q = vec2(abs(p.x), p.y);
    float head = tri(q, vec2(10.5, 0.0), vec2(5.5, -4.6), vec2(5.5, 4.6)) - 0.9;
    return min(line, head);
}

// Smaller heads, for four at once.
float cross_arrow(vec2 p) {
    float line = seg(p, vec2(-7.0, 0.0), vec2(7.0, 0.0), 1.1);
    vec2 q = vec2(abs(p.x), p.y);
    return min(line, tri(q, vec2(10.5, 0.0), vec2(7.0, -3.3), vec2(7.0, 3.3)) - 0.8);
}

float beam(vec2 p) {
    float stem = seg(p, vec2(0.0, -7.5), vec2(0.0, 7.5), 1.0);
    vec2 q = vec2(abs(p.x), abs(p.y));
    float serif = seg(q, vec2(0.0, 8.2), vec2(3.2, 9.2), 1.0);
    return join(stem, serif, 1.2);
}

// A paw: a palm and four fingers, out (grab) or folded in (grabbing).
float paw(vec2 p, float reach) {
    float palm = length(p - vec2(0.0, 2.2)) - (6.2 - 0.8 * (1.0 - reach));
    float d = palm;
    for (int i = 0; i < 4; i++) {
        float a = radians(-63.0 + 42.0 * float(i));
        vec2 dir = vec2(sin(a), -cos(a));
        float finger = seg(p, dir * 3.0 + vec2(0.0, 2.2), dir * (3.0 + 5.4 * reach) + vec2(0.0, 2.2), 2.3);
        d = join(d, finger, 1.4);
    }
    return d;
}

// What a kind looks like. Kinds as in `cursor.rs`.
float kind(float which, vec2 p, float angle, float t) {
    int k = int(which + 0.5);
    vec2 badge = p - u_move.xy - vec2(u_place.w + 6.5, 4.0);
    if (k == 0) return drop(p);
    if (k == 1) return drop(p);
    if (k == 2) return beam(turn(p, angle));
    if (k == 3) return min(cross_arrow(p), cross_arrow(turn(p, PI * 0.5)));
    if (k == 4) return double_arrow(turn(p, angle));
    if (k == 5) {
        vec2 q = abs(p);
        return min(seg(q, vec2(3.0, 0.0), vec2(9.5, 0.0), 0.9), seg(q, vec2(0.0, 3.0), vec2(0.0, 9.5), 0.9));
    }
    if (k == 6) return min(ring(p, 7.5, 1.6), seg(turn(p, PI * 0.25), vec2(-7.0, 0.0), vec2(7.0, 0.0), 1.6));
    if (k == 7) return spinner(p, 7.5, 1.8, t);
    if (k == 8) return min(drop(p), spinner(badge, 3.8, 1.2, t));
    if (k == 9) return min(drop(p), length(badge) - 3.0);
    if (k == 10 || k == 11) {
        float glass = min(ring(p, 6.0, 1.4), seg(p, vec2(4.6, 4.6), vec2(10.0, 10.0), 1.9));
        float minus = seg(p, vec2(-2.6, 0.0), vec2(2.6, 0.0), 0.8);
        float plus = min(minus, seg(p, vec2(0.0, -2.6), vec2(0.0, 2.6), 0.8));
        return min(glass, k == 10 ? plus : minus);
    }
    if (k == 12) {
        float plus = min(seg(badge, vec2(-3.2, 0.0), vec2(3.2, 0.0), 1.1), seg(badge, vec2(0.0, -3.2), vec2(0.0, 3.2), 1.1));
        return min(drop(p), plus);
    }
    if (k == 13) return min(drop(p), ring(badge, 2.8, 1.0));
    if (k == 14) {
        float lines = min(seg(badge, vec2(-3.0, -2.0), vec2(3.0, -2.0), 0.9), seg(badge, vec2(-3.0, 2.0), vec2(3.0, 2.0), 0.9));
        return min(drop(p), lines);
    }
    if (k == 15) return paw(p, 1.0);
    return paw(p, 0.45);
}

// How much of a kind is in the accent: the hand and the grabbing paw.
float accented(float which) {
    int k = int(which + 0.5);
    return (k == 1 || k == 16) ? 1.0 : 0.0;
}

// How much of a kind is the drop, which is clear, and not a solid glyph.
float glassy(float which) {
    int k = int(which + 0.5);
    return (k == 0 || k == 1 || k == 8 || k == 9 || (k >= 12 && k <= 14)) ? 1.0 : 0.0;
}

// Whether one kind can bend straight into the other: two drops, two paws,
// or the same.
bool alike() {
    vec2 k = floor(u_shape.xy + 0.5);
    return k.x == k.y || glassy(k.x) * glassy(k.y) > 0.5 || min(k.x, k.y) > 14.5;
}

// How large each kind is: one is drawn up into the hotspot while the other
// grows out of it. As in cursor.rs.
vec2 sizes() {
    if (alike()) return vec2(1.0);
    return max(sqrt(vec2(1.0 - u_shape.z, u_shape.z)), 0.05);
}

float field(vec2 p) {
    // Pressed, a glyph shrinks toward the hotspot; the drop squashes itself.
    vec2 q = p / (1.0 - 0.14 * u_move.z);
    vec2 s = sizes();
    float m = u_shape.z;
    float a = s.x * kind(u_shape.x, mix(q, p, glassy(u_shape.x)) / s.x, u_place.z, u_move.w);
    float b = s.y * kind(u_shape.y, mix(q, p, glassy(u_shape.y)) / s.y, u_shape.w, u_move.w);
    if (alike()) return mix(a, b, m);
    // What is nearly gone thins away; between, both are one piece of jelly,
    // held together by a bead on the hotspot.
    a += 2.0 * smoothstep(0.6, 1.0, m);
    b += 2.0 * (1.0 - smoothstep(0.0, 0.4, m));
    float both = 4.0 * m * (1.0 - m);
    float bead = length(p) - 3.6 * both + 1.0 - both;
    return join(join(a, b, 0.01 + 4.0 * both), bead, 0.01 + 3.0 * both);
}

void main() {
    vec2 p = (v_coords * size - size * 0.5 - u_place.xy) / u_unit;
    float px = 1.0 / u_unit;
    float d = field(p);
    float inside = clamp(0.5 - d / px, 0.0, 1.0);
    float edge = 1.1;
    float line = clamp(0.5 - (d - edge) / px, 0.0, 1.0) * (1.0 - inside);
    // A soft shadow, falling a little below.
    float away = field(p - vec2(0.0, 1.4));
    float shade = 0.28 * pow(clamp(1.0 - away / 4.5, 0.0, 1.0), 2.0) * (1.0 - inside) * (1.0 - line);

    float lean = mix(accented(u_shape.x), accented(u_shape.y), clamp(u_shape.z, 0.0, 1.0));
    vec4 fill = mix(u_fill, u_accent, lean);
    // The drop is solid at its tip, to aim with, and clears into the belly,
    // where the lens shows; a rim of ink keeps its outline on any picture.
    float clear = mix(glassy(u_shape.x), glassy(u_shape.y), clamp(u_shape.z, 0.0, 1.0));
    vec2 grown = sizes();
    p /= glassy(u_shape.x) > 0.5 ? grown.x : grown.y;
    vec2 way = u_move.xy - TIP;
    float far = dot(p - TIP, way) / dot(way, way);
    // A badge, beyond the belly, is solid.
    float body = 1.0 - smoothstep(0.0, 1.0, length(p - u_move.xy) - u_place.w - 1.0);
    body = max(body, 1.0 - step(0.9, far));
    float open = clear * body * smoothstep(0.15, 0.85, far) * smoothstep(0.6, 2.0, -d);
    fill.a *= 1.0 - open * mix(0.82, 0.3, lean);
    // The rim of a coloured drop is ink too.
    fill.rgb = mix(fill.rgb, u_fill.rgb, lean * clear * (1.0 - smoothstep(0.5, 1.5, -d)));
    // Light caught high on the belly.
    vec2 spot = (p - u_move.xy) / u_place.w + vec2(0.3, 0.38);
    float glint = 0.75 * clear * body * exp(-dot(spot, spot) * 16.0);
    vec4 color = vec4(fill.rgb, 1.0) * fill.a * inside;
    color = mix(color, vec4(1.0), glint * inside);
    color += vec4(u_edge.rgb, 1.0) * u_edge.a * line;
    color.a += shade;
    gl_FragColor = color * alpha;
}
