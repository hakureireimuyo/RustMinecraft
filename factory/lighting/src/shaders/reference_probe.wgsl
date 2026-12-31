// Day, evening, midnight. Direction stays fixed to isolate the palette and lightmap.
@group(0) @binding(0) var<storage, read_write> samples: array<vec4<f32>>;

@compute @workgroup_size(1)
fn probe(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    let seconds = array(14400.0, 41400.0, 64800.0);
    let levels = array(vec2f(4, 14), vec2f(8, 15), vec2f(13, 15));
    let hdr = array(vec3f(0.035, 1.12, 5.6), vec3f(0.05, 1.6, 8.0), vec3f(0.075, 2.4, 12.0));
    let bloom = array(vec3f(2.4, 0.48, 0.4), vec3f(1.8, 0.36, 0.3), vec3f(0.0));
    let lm = reference_lightmap(levels[i]);
    let sky = reference_sky(seconds[i] / 86400.0, pack_linear(vec3f(0.32, 0.48, 0.8)));
    let fill = reference_fill(sky, vec3f(1, 0, 0), vec3f(0.6, 0.8, 0));
    let albedo = pack_linear(vec3f(0.84, 0.56, 0.40) * 0.8);
    let light = reference_light(albedo, lm, fill, sky.direct, 0.6, true);
    samples[2*i] = vec4f(light.ambient + light.direct + light.local, light.visibility);
    samples[2*i + 1] = vec4f(reference_display(hdr[i], bloom[i]), lm.x);
}
