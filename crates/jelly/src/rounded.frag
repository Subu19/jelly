#version 100

//_DEFINES_

#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif
#extension GL_OES_standard_derivatives : enable

precision highp float;
#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif

uniform float alpha;
varying vec2 v_coords;

#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

// The visible rectangle in framebuffer pixels: left, top, right, bottom.
uniform vec4 u_rect;
// Corner radius, and how much smaller than normal this is.
uniform vec2 u_look;

//_SHAPE_

void main() {
    vec4 color;
    if (u_look.y < 0.8) {
        // Drawn small, one look would miss most of the picture.
        vec2 x = dFdx(v_coords) * 0.25;
        vec2 y = dFdy(v_coords) * 0.25;
        color = 0.25 * (texture2D(tex, v_coords + x + y) + texture2D(tex, v_coords + x - y)
                        + texture2D(tex, v_coords - x + y) + texture2D(tex, v_coords - x - y));
    } else {
        color = texture2D(tex, v_coords);
    }
    vec2 half_size = (u_rect.zw - u_rect.xy) * 0.5;
    float d = shape(gl_FragCoord.xy - u_rect.xy - half_size, half_size, u_look.x);
    float cover = alpha * clamp(0.5 - d, 0.0, 1.0);

#if defined(NO_ALPHA)
    color = vec4(color.rgb, 1.0) * cover;
#else
    color = color * cover;
#endif

#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif

    gl_FragColor = color;
}
