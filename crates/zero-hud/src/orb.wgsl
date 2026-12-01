// ZERO — Stealth Flux Orb WGSL Fragment Shader
// Fuses matte-obsidian Batman stealth armor with Back-to-the-Future rotating flux energy arcs
// and audio-reactive echolocation sonar waves (premultiplied alpha for crisp Win11 transparency).

struct OrbUniforms {
    time: f32,
    audio_level: f32,
    spin_speed: f32,
    pulse_rate: f32,
    primary_rgb: vec3<f32>,
    _pad0: f32,
    accent_rgb: vec3<f32>,
    state_id: f32,
};

@group(0) @binding(0)
var<uniform> u: OrbUniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// Fullscreen triangle (3 vertices, zero vertex buffer overhead).
@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var pts = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(3.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let p = pts[idx];
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = p; // -1..1 across square orb viewport
    return out;
}

fn rot2d(p: vec2<f32>, a: f32) -> vec2<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec2<f32>(p.x * c - p.y * s, p.x * s + p.y * c);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let p = in.uv;
    let r = length(p);
    let angle = atan2(p.y, p.x);

    // Smooth breathing + live voice reactivity
    let breath = 0.5 + 0.5 * sin(u.time * u.pulse_rate);
    let audio = clamp(u.audio_level, 0.0, 1.0);
    let core_radius = 0.44 + 0.025 * breath + 0.075 * audio;

    // 1. Matte-obsidian stealth sphere body with subtle 3D specular shading
    let body_mask = smoothstep(core_radius + 0.03, core_radius - 0.02, r);
    let z = sqrt(max(0.0, core_radius * core_radius - r * r));
    let n = normalize(vec3<f32>(p.x, p.y, z + 0.001));
    let light_dir = normalize(vec3<f32>(-0.35, 0.55, 0.76));
    let diff = max(dot(n, light_dir), 0.0);
    let fresnel = pow(1.0 - max(n.z, 0.0), 2.6);

    let obsidian = vec3<f32>(0.03, 0.04, 0.06) + vec3<f32>(0.07, 0.09, 0.12) * diff;
    var color = obsidian * body_mask;

    // 2. Back-to-the-Future 3-branch Flux Core inside the obsidian sphere
    let rp = rot2d(p, u.time * u.spin_speed);
    let flux_angle = atan2(rp.y, rp.x);
    // 3 symmetric flux spokes (120 degrees apart)
    let spoke_wave = abs(cos(flux_angle * 1.5));
    let spoke_line = pow(spoke_wave, 16.0) * smoothstep(core_radius * 0.92, 0.06, r);
    let inner_energy = (0.35 + 0.65 * audio + 0.25 * breath) * spoke_line;
    let center_glow = exp(-r * 7.5) * (0.55 + 0.85 * audio + 0.25 * breath);
    color += (u.primary_rgb * inner_energy * 0.95 + u.accent_rgb * center_glow) * body_mask;

    // 3. Stealth Rim Halo + Audio-Driven Waveform Ring
    let wave_mod = sin(angle * 8.0 - u.time * (3.5 + u.spin_speed * 2.0)) * (0.012 + 0.035 * audio)
                 + cos(angle * 5.0 + u.time * 2.4) * (0.008 + 0.022 * audio);
    let ring_r = core_radius + 0.06 + wave_mod;
    let ring_dist = abs(r - ring_r);
    let ring_core = exp(-ring_dist * 42.0) * (0.75 + 0.8 * audio + 0.2 * breath);
    let ring_halo = exp(-ring_dist * 11.0) * (0.30 + 0.45 * audio);

    // Subtle rotating segmented Bat-HUD outer reticle ticks
    let seg_angle = angle + u.time * (u.spin_speed * 0.45);
    let seg_mask = smoothstep(0.15, 0.35, sin(seg_angle * 6.0));
    let outer_ring = exp(-abs(r - (core_radius + 0.16)) * 55.0) * seg_mask * (0.35 + 0.45 * audio);

    // 4. Expanding Echolocation / Sonar Ripple when Listening or Speaking
    let ripple_phase = fract(u.time * 0.75);
    let ripple_r = core_radius + ripple_phase * 0.44;
    let ripple_strength = (1.0 - ripple_phase) * smoothstep(0.05, 0.35, audio + step(0.5, u.state_id) * 0.18);
    let sonar = exp(-abs(r - ripple_r) * 32.0) * ripple_strength * 0.55;

    // Combine stealth rim + flux glow + sonar wave
    let glow_rgb = u.primary_rgb * (fresnel * 1.15 * body_mask + ring_halo + outer_ring)
                 + u.accent_rgb * (ring_core + sonar);
    color += glow_rgb;

    // Soft circular outer fade so zero rectangular edges ever appear
    let edge_fade = smoothstep(0.98, 0.74, r);
    let glow_alpha = clamp(ring_core + ring_halo * 0.85 + outer_ring * 0.8 + sonar * 0.75, 0.0, 1.0);
    let alpha = clamp(max(body_mask * 0.94, glow_alpha), 0.0, 1.0) * edge_fade;

    // Premultiplied alpha output for crisp Win11 DirectComposition transparency
    return vec4<f32>(color * alpha, alpha);
}
