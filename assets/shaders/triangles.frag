#if __VERSION__ >= 330
in vec4 ink;
in vec2 edge;
out vec4 pixel;
#else
varying vec4 ink;
varying vec2 edge;
#define pixel gl_FragColor
#endif

void main() {
    pixel = vec4(ink.rgb, ink.a * clamp(edge.y - abs(edge.x), 0.0, 1.0));
}
