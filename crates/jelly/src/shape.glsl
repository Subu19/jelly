// Distance to a rectangle with round corners, negative inside. The corners
// have the same curve as the glass: it starts early and ramps up.
float shape(vec2 p, vec2 half_size, float radius) {
    float reach = min(radius * 1.35, min(half_size.x, half_size.y));
    vec2 q = abs(p) - half_size + reach;
    if (reach < 0.5 || q.x <= 0.0 || q.y <= 0.0) {
        return max(q.x, q.y) - reach;
    }
    q /= reach;
    return (pow(pow(q.x, 2.83) + pow(q.y, 2.83), 1.0 / 2.83) - 1.0) * reach;
}
