// Halves the backdrop with a tent filter. Lookups stop at the filled part of
// the texture, which also repeats its border into the pixels around it.
precision highp float;

uniform sampler2D u_source;     // only the level to read is visible
uniform vec2 u_filled;          // filled part of that level, in its pixels
out vec4 o_color;

vec3 at(vec2 p) {
    vec2 size = vec2(textureSize(u_source, 0));
    return textureLod(u_source, clamp(p, vec2(0.5), max(u_filled - 0.5, 0.5)) / size, 0.0).rgb;
}

void main() {
    vec2 p = gl_FragCoord.xy * 2.0;
    vec3 c = at(p) * 4.0;
    c += at(p + vec2(-1.0, -1.0)) + at(p + vec2(1.0, -1.0));
    c += at(p + vec2(-1.0, 1.0)) + at(p + vec2(1.0, 1.0));
    o_color = vec4(c / 8.0, 1.0);
}
