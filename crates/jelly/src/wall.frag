//_DEFINES_

// The wallpaper: sheets of jelly that lie over each other in the evening.
// Soft inside, with a lit fold, so glass has something to bend.

precision highp float;
varying vec2 v_coords;
uniform vec2 size;
uniform float alpha;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

float edge(float x, float a, float b, float c, float d) {
    return a + b * sin(x * c + d) + b * 0.45 * sin(x * c * 2.3 + d * 1.7);
}

// One sheet below the line `at`: translucent, brighter along its fold.
vec3 sheet(vec3 below, float y, float at, vec3 color, float body, float px) {
    float d = y - at;
    float cover = smoothstep(-px, px, d);
    float fold = exp(-max(d, 0.0) * 26.0);
    float depth = exp(-max(d, 0.0) * 2.6);
    vec3 lit = mix(below * (0.55 + 0.6 * color), color, body * (0.35 + 0.65 * depth));
    lit += color * fold * 0.34 + vec3(1.0, 0.93, 0.85) * exp(-abs(d) * 190.0) * 0.20;
    float shade = exp(-max(-d, 0.0) * 14.0) * 0.30;
    return mix(below * (1.0 - shade), lit, cover);
}

float noise(vec2 p) {
    return fract(sin(dot(p, vec2(12.9898, 78.233))) * 43758.5453);
}

void main() {
    float ratio = size.x / size.y;
    vec2 p = vec2(v_coords.x * ratio, v_coords.y);
    float px = 1.2 / size.y;
    float x = p.x;

    vec3 night = mix(vec3(0.020, 0.052, 0.075), vec3(0.045, 0.135, 0.155), v_coords.y);
    float sun = length(p - vec2(ratio * 0.72, 0.30));
    night += vec3(1.0, 0.42, 0.20) * 0.40 * exp(-sun * sun * 5.5);
    float disc = smoothstep(0.150 + px, 0.150 - px, sun);
    night = mix(night, mix(vec3(1.0, 0.72, 0.42), vec3(0.98, 0.38, 0.30), p.y * 2.4), disc);

    vec3 c = night;
    c = sheet(c, p.y, edge(x, 0.40, 0.060, 2.1, 0.6), vec3(0.93, 0.33, 0.28), 0.50, px);
    c = sheet(c, p.y, edge(x, 0.54, 0.070, 1.7, 2.4), vec3(0.62, 0.16, 0.30), 0.62, px);
    c = sheet(c, p.y, edge(x, 0.67, 0.055, 2.4, 4.1), vec3(0.10, 0.42, 0.43), 0.66, px);
    c = sheet(c, p.y, edge(x, 0.83, 0.050, 1.9, 5.6), vec3(0.03, 0.20, 0.25), 0.80, px);

    // Wide gradients show steps without a little noise.
    c += (noise(gl_FragCoord.xy) - 0.5) / 255.0;
    gl_FragColor = vec4(clamp(c, 0.0, 1.0), 1.0) * alpha;
}
