uniform vec4 rotation;
uniform vec4 viewport;
#if __VERSION__ >= 330
layout(location=0) in vec4 position_in;
layout(location=1) in vec4 color_in;
layout(location=2) in vec4 other_in;
out vec4 ink;
out vec2 edge;
#else
#define position_in gl_Vertex
#define color_in gl_Color
#define other_in gl_MultiTexCoord0
varying vec4 ink;
varying vec2 edge;
#endif
vec3 rotate_model(vec3 p) {
    vec3 t = 2.0 * cross(rotation.xyz,p);
    return p + rotation.w*t + cross(rotation.xyz,t);
}
void main() {
    vec4 pos=position_in, other=other_in;
    vec2 xy=pos.xy*viewport.xy*vec2(1,-1)+vec2(-1,1);
    ink=color_in;
    edge=vec2(0,1);
    if (pos.w != 0.0) {
        vec3 a=rotate_model(pos.xyz), b=rotate_model(other.xyz);
        vec2 p=a.xy*(3.0*viewport.z/(3.0-a.z));
        vec2 d=b.xy*(3.0*viewport.z/(3.0-b.z))-p;
        vec2 normal=vec2(-d.y,d.x)/max(length(d),0.0001);
        float band=viewport.w*(abs(normal.x)+abs(normal.y));
        float radius=1.0+0.5*band;
        xy=(p+normal*(other.w*radius))*viewport.xy;
        if (band>0.0) edge=vec2(2.0*ink.r-1.0,1)* (radius/band);
        float z=0.5*(a.z+b.z);
        ink.rgb=vec3(pos.w<0.0 ? 0.3+0.7*clamp((z+1.0)*0.5,0.0,1.0) : clamp(0.2+pos.w*z,0.0,1.0));
        if (pos.w>0.0 && min(a.z,b.z)<=0.0) xy=vec2(2);
    }
    gl_Position=vec4(xy,0,1);
}
