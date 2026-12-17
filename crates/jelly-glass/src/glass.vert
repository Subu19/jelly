uniform mat3 u_projection;
uniform vec4 u_rect;            // left, top, right, bottom
out vec2 v_p;

void main() {
    v_p = mix(u_rect.xy, u_rect.zw, vec2(gl_VertexID & 1, gl_VertexID >> 1));
    gl_Position = vec4((u_projection * vec3(v_p, 1.0)).xy, 0.0, 1.0);
}
