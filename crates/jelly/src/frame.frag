//_DEFINES_

precision highp float;
varying vec2 v_coords;
uniform vec2 size;
uniform float alpha;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

uniform vec4 u_fill;
uniform vec4 u_edge;
// Corner radius, width of the line, strength of the shadow, room around.
uniform vec4 u_look;

//_SHAPE_

void main() {
    vec2 half_size = size * 0.5 - u_look.w;
    vec2 p = v_coords * size - size * 0.5;
    float d = shape(p, half_size, u_look.x);
    float inside = clamp(0.5 - d, 0.0, 1.0);
    float line = u_look.y > 0.0 ? clamp(u_look.y + 0.5 - d, 0.0, 1.0) * (1.0 - inside) : 0.0;

    // Falls a little below, and never darkens what it belongs to.
    float away = shape(p - vec2(0.0, u_look.w * 0.18), half_size, u_look.x);
    float fall = clamp(1.0 - away / (u_look.w * 0.82), 0.0, 1.0);
    float shade = u_look.z * fall * fall * (1.0 - inside) * (1.0 - line * u_edge.a);

    vec4 color = vec4(u_fill.rgb, 1.0) * u_fill.a * inside;
    color += vec4(u_edge.rgb, 1.0) * u_edge.a * line;
    color.a += shade;
    gl_FragColor = color * alpha;
}
