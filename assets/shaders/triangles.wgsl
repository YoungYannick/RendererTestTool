struct Varying {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
}

struct View { rotation: vec4<f32>, viewport: vec4<f32> }
var<immediate> view: View;
fn rotate_model(p: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(view.rotation.xyz, p);
    return p + view.rotation.w*t + cross(view.rotation.xyz,t);
}
@vertex
fn vs_main(@location(0) pos: vec4<f32>, @location(1) ink: vec4<f32>, @location(2) other: vec4<f32>) -> Varying {
    var xy = pos.xy * view.viewport.xy * vec2<f32>(1,-1) + vec2<f32>(-1,1);
    var color = ink;
    if pos.w != 0.0 {
        let a = rotate_model(pos.xyz);
        let b = rotate_model(other.xyz);
        let p = a.xy * (3.0 * view.viewport.z / (3.0 - a.z));
        let d = b.xy * (3.0 * view.viewport.z / (3.0 - b.z)) - p;
        xy = (p + vec2<f32>(-d.y,d.x) * (other.w / max(length(d),0.0001))) * view.viewport.xy;
        let z = 0.5 * (a.z+b.z);
        let shade = select(saturate(0.2+pos.w*z), 0.3+0.7*saturate((z+1.0)*0.5), pos.w < 0.0);
        color = vec4<f32>(vec3<f32>(shade),ink.a);
        if pos.w > 0.0 && min(a.z,b.z) <= 0.0 { xy = vec2<f32>(2); }
    }
    return Varying(vec4<f32>(xy, 0.0, 1.0), color);
}

@fragment
fn ps_main(input: Varying) -> @location(0) vec4<f32> {
    return input.color;
}
