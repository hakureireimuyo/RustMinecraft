struct SkyVertexOutput {
    @invariant @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) vertex_index: u32) -> SkyVertexOutput {
    let positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: SkyVertexOutput;
    out.position = vec4<f32>(positions[vertex_index], 1.0, 1.0);
    out.uv = positions[vertex_index] * vec2<f32>(0.5, -0.5) + 0.5;
    return out;
}

fn star_field(ray: vec3<f32>) -> vec2<f32> {
    let a = abs(ray);
    var face = 0u;
    var uv: vec2<f32>;
    if a.x >= a.y && a.x >= a.z {
        uv = ray.yz / max(a.x, 1e-5);
        face = select(1u, 0u, ray.x > 0.0);
    } else if a.y >= a.z {
        uv = ray.xz / max(a.y, 1e-5);
        face = select(3u, 2u, ray.y > 0.0);
    } else {
        uv = ray.xy / max(a.z, 1e-5);
        face = select(5u, 4u, ray.z > 0.0);
    }
    let cells = 30.0;
    let grid = (uv * 0.5 + 0.5) * cells;
    let cell = floor(grid);
    let local = fract(grid);
    let offset = vec2<f32>(f32(face) * 53.0, f32(face) * 17.0);
    let seed = hash21(cell + offset);
    let center = vec2<f32>(
        hash21(cell + offset + vec2<f32>(19.1, 7.7)),
        hash21(cell + offset + vec2<f32>(3.4, 41.3)),
    );
    let inside = step(0.2, center.x) * step(center.x, 0.8)
        * step(0.2, center.y) * step(center.y, 0.8);
    let present = step(0.7, seed);
    let shape = 1.0 - smoothstep(0.03, 0.09, distance(local, center));
    let brightness = mix(0.35, 1.0, hash21(cell + offset + vec2<f32>(7.3, 23.9)));
    return vec2<f32>(present * inside * shape * brightness, seed);
}

// 日轮作为散射背景上的附加辐射源，低太阳下不会反比日周天空更暗。
fn mellow_solar_disc(sky: vec3<f32>, ray: vec3<f32>, sun: vec3<f32>) -> vec3<f32> {
    let low = 1.0 - smoothstep(0.0, 0.55, sun.y);
    let radius = mix(0.0145, 0.030, low);
    let angle = length(ray - sun);
    let edge = max(fwidth(angle) * 0.5 + 0.00001, radius * 0.20 * low);
    let disc = 1.0 - smoothstep(radius - edge, radius + edge, angle);
    let visible = smoothstep(-0.008, 0.008, ray.y) * smoothstep(-0.075, 0.0, sun.y);
    let white = vec3<f32>(6.5);
    let orange = vec3<f32>(3.4, 0.52, 0.07);
    let color = mix(orange, white, smoothstep(0.15, 0.70, sun.y));
    let halo = exp(-abs(angle - radius) * 24.0) * low;
    let glow = vec3<f32>(0.42, 0.11, 0.018) * halo;
    return sky + (glow + color * disc) * visible;
}

fn sky_ray(uv: vec2<f32>) -> vec3<f32> {
    let ndc = uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let world = globals.inv_view_proj * vec4<f32>(ndc, 0.5, 1.0);
    return normalize(world.xyz / world.w - globals.camera_pos_far.xyz);
}

@fragment
fn fs_sky(in: SkyVertexOutput) -> @location(0) vec4<f32> {
    if globals.fog.w >= 1.0 {
        return vec4<f32>(haze_color(globals.horizon_color.rgb), 1.0);
    }
    let ray = sky_ray(in.uv);
    let sun = normalize(globals.sun.xyz);
    let night = globals.sky_phase.x;
    if globals.material_flags.z == 0u {
        let sky = mix(globals.horizon_color.rgb, globals.zenith_color.rgb, smoothstep(0.0, 0.8, ray.y));
        let right = normalize(cross(sun, vec3<f32>(0.0, 0.0, 1.0)));
        let up = cross(right, sun);
        let extent = max(abs(dot(ray, right)), abs(dot(ray, up)));
        let disc = select(vec3<f32>(0.78, 0.85, 1.0), vec3<f32>(1.0, 1.0, 0.88), dot(ray, sun) > 0.0);
        return vec4<f32>(select(sky, disc, extent < 0.045 && ray.y > 0.0), 1.0);
    }
    var color = mellow_solar_disc(sky_radiance(ray), ray, sun);

    let moon_dot = dot(ray, -sun);
    let moon_disc = smoothstep(cos(0.014), cos(0.009), moon_dot) * night;
    let moon_halo = pow(max(moon_dot, 0.0), 36.0) * night * 0.12;
    color += vec3<f32>(0.38, 0.50, 0.85) * moon_halo;
    color = mix(color, vec3<f32>(0.72, 0.82, 1.0), moon_disc);

    if ray.y > -0.02 {
        let star = star_field(ray);
        let twinkle = 0.82 + 0.18 * sin(globals.sky_params.z * 1.1 + star.y * 6.28318);
        let horizon_fade = smoothstep(-0.02, 0.10, ray.y);
        color += vec3<f32>(0.64, 0.76, 1.0) * star.x * twinkle * night * horizon_fade;
    }

    let painted = skybox_far_clouds(color, ray, globals.weather.w);
    return vec4<f32>(haze_color(painted), 1.0);
}
