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
// The trail (where the body lags to, pointer pixels), the press (0 to 1),
// and seconds, for the spinner.
uniform vec4 u_move;
uniform vec4 u_fill;
uniform vec4 u_edge;
uniform vec4 u_accent;
// Screen pixels per pointer pixel.
uniform float u_unit;
// Where the hotspot lies from the middle (screen pixels), and the angle of
// the kind it comes from.
uniform vec3 u_place;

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

// The plain arrow: a rounded dart with a notch, its tip on the hotspot.
float arrow(vec2 p) {
    vec2 tip = vec2(1.3, 1.7), notch = vec2(5.6, 12.9);
    return min(tri(p, tip, vec2(1.7, 17.0), notch), tri(p, tip, notch, vec2(12.2, 12.0))) - 1.4;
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

// A pointing hand, the tip of its finger on the hotspot.
float hand(vec2 p) {
    float finger = seg(p, vec2(0.0, 2.4), vec2(0.0, 10.0), 2.4);
    float palm = length(p - vec2(2.2, 14.2)) - 5.6;
    float thumb = seg(p, vec2(-1.5, 13.5), vec2(-5.2, 11.2), 2.0);
    float knuckles = seg(p, vec2(4.0, 9.6), vec2(7.0, 11.6), 2.2);
    return join(join(join(finger, palm, 2.0), thumb, 1.2), knuckles, 1.6);
}

// What a kind looks like. Kinds as in `cursor.rs`.
float kind(float which, vec2 p, float angle, float t) {
    int k = int(which + 0.5);
    vec2 badge = p - vec2(14.0, 16.5);
    if (k == 0) return arrow(p);
    if (k == 1) return hand(p);
    if (k == 2) return beam(turn(p, angle));
    if (k == 3) return min(cross_arrow(p), cross_arrow(turn(p, PI * 0.5)));
    if (k == 4) return double_arrow(turn(p, angle));
    if (k == 5) {
        vec2 q = abs(p);
        return min(seg(q, vec2(3.0, 0.0), vec2(9.5, 0.0), 0.9), seg(q, vec2(0.0, 3.0), vec2(0.0, 9.5), 0.9));
    }
    if (k == 6) return min(ring(p, 7.5, 1.6), seg(turn(p, PI * 0.25), vec2(-7.0, 0.0), vec2(7.0, 0.0), 1.6));
    if (k == 7) return spinner(p, 7.5, 1.8, t);
    if (k == 8) return min(arrow(p), spinner(badge, 3.8, 1.2, t));
    if (k == 9) return min(arrow(p), length(badge) - 3.0);
    if (k == 10 || k == 11) {
        float glass = min(ring(p, 6.0, 1.4), seg(p, vec2(4.6, 4.6), vec2(10.0, 10.0), 1.9));
        float minus = seg(p, vec2(-2.6, 0.0), vec2(2.6, 0.0), 0.8);
        float plus = min(minus, seg(p, vec2(0.0, -2.6), vec2(0.0, 2.6), 0.8));
        return min(glass, k == 10 ? plus : minus);
    }
    if (k == 12) {
        float plus = min(seg(badge, vec2(-3.2, 0.0), vec2(3.2, 0.0), 1.1), seg(badge, vec2(0.0, -3.2), vec2(0.0, 3.2), 1.1));
        return min(arrow(p), plus);
    }
    if (k == 13) return min(arrow(p), ring(badge, 2.8, 1.0));
    if (k == 14) {
        float lines = min(seg(badge, vec2(-3.0, -2.0), vec2(3.0, -2.0), 0.9), seg(badge, vec2(-3.0, 2.0), vec2(3.0, 2.0), 0.9));
        return min(arrow(p), lines);
    }
    if (k == 15) return paw(p, 1.0);
    if (k == 17) return length(p) - 3.0;
    return paw(p, 0.45);
}

// How much of a kind is in the accent: the hand and the grabbing paw.
float accented(float which) {
    int k = int(which + 0.5);
    return (k == 1 || k == 16) ? 1.0 : 0.0;
}

float field(vec2 p) {
    // The tip stays on the hotspot; the body farther out trails behind.
    vec2 q = p - u_move.xy * smoothstep(3.0, 20.0, length(p));
    // Pressed, it shrinks toward the hotspot.
    q /= 1.0 - 0.14 * u_move.z;
    float a = kind(u_shape.x, q, u_place.z, u_move.w);
    float b = kind(u_shape.y, q, u_shape.w, u_move.w);
    return mix(a, b, u_shape.z);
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
    vec4 color = vec4(fill.rgb, 1.0) * fill.a * inside;
    color += vec4(u_edge.rgb, 1.0) * u_edge.a * line;
    color.a += shade;
    gl_FragColor = color * alpha;
}
