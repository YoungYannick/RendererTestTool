#version 120
uniform vec4 rotation;
uniform vec4 viewport;
varying vec4 ink;
vec3 rotate_model(vec3 p) {
    vec3 t = 2.0 * cross(rotation.xyz,p);
    return p + rotation.w*t + cross(rotation.xyz,t);
}
void main() {
    vec4 pos=gl_Vertex, other=gl_MultiTexCoord0;
    vec2 xy=pos.xy*viewport.xy*vec2(1,-1)+vec2(-1,1);
    ink=gl_Color;
    if (pos.w != 0.0) {
        vec3 a=rotate_model(pos.xyz), b=rotate_model(other.xyz);
        vec2 p=a.xy*(3.0*viewport.z/(3.0-a.z));
        vec2 d=b.xy*(3.0*viewport.z/(3.0-b.z))-p;
        xy=(p+vec2(-d.y,d.x)*(other.w/max(length(d),0.0001)))*viewport.xy;
        float z=0.5*(a.z+b.z);
        ink.rgb=vec3(pos.w<0.0 ? 0.3+0.7*clamp((z+1.0)*0.5,0.0,1.0) : clamp(0.2+pos.w*z,0.0,1.0));
        if (pos.w>0.0 && min(a.z,b.z)<=0.0) xy=vec2(2);
    }
    gl_Position=vec4(xy,0,1);
}
