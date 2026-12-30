use glam::{Mat4, Vec3, vec3};
use killer_assets::characters::{Part, load_part};
use killer_assets::client::Client;
use killer_assets::options::{ClientOptions, ENV_INT_FIXTURE};
use killer_assets::scene::emitters::effect_asset;
use killer_assets::scene::{Neighbours, build_scene_with};
use killer_assets::textures::{BankSource, TextureBank};
use killer_assets::timeenv::TimeEnv;
use killer_render::camera::Camera;
use killer_render::environment::Environment;
use killer_render::headless::Headless;
use killer_render::postprocess::PostProcessSettings;
use killer_render::renderer::EffectPlacement;
use killer_render::skinned::CharacterInstance;
use killer_render::video::Enhancements;
use std::path::PathBuf;
use std::time::Instant;

fn armor_parts(client: &mut Client) -> Vec<Part> {
    let tables = client.tables().unwrap();
    let mut keys: Vec<_> = tables.armorgrp.keys().copied().collect();
    keys.sort_unstable();
    let mut parts = Vec::new();
    let mut seen_meshes = std::collections::BTreeSet::new();
    for key in keys {
        let armor = &tables.armorgrp[&key];
        for row in &armor.rows {
            for (index, texture) in row.textures.iter().enumerate() {
                if let Some(mesh) = row.meshes.get(index).filter(|mesh| !mesh.is_empty())
                    && mesh.to_lowercase().contains("fighter")
                    && seen_meshes.insert(mesh.to_lowercase())
                {
                    parts.push(Part::new(mesh.clone(), vec![texture.clone()]));
                    if parts.len() >= 4 {
                        return parts;
                    }
                }
            }
        }
    }
    parts
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn diff_rgba(a: &[u8], b: &[u8]) -> (u8, f64, f64) {
    assert_eq!(a.len(), b.len(), "reference image size mismatch");
    let mut max_diff = 0u8;
    let mut sum_diff = 0u64;
    let mut exact_pixels = 0u64;
    let total_pixels = (a.len() / 4) as u64;
    for (pa, pb) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        let mut p_max = 0u8;
        for c in 0..3 {
            let d = pa[c].abs_diff(pb[c]);
            p_max = p_max.max(d);
            sum_diff += u64::from(d);
        }
        max_diff = max_diff.max(p_max);
        if p_max == 0 {
            exact_pixels += 1;
        }
    }
    let mean = sum_diff as f64 / (total_pixels * 3).max(1) as f64;
    let pct_exact = exact_pixels as f64 * 100.0 / total_pixels.max(1) as f64;
    (max_diff, mean, pct_exact)
}

fn render_gpu_only(headless: &mut Headless, camera: &Camera, env: &Environment) -> f64 {
    let size = headless.size();
    let (color_view, depth_view) = headless.targets();
    let cpu_begin = Instant::now();
    let mut encoder = headless.renderer_mut().device().create_command_encoder(&Default::default());
    headless.renderer_mut().render(&mut encoder, &color_view, &depth_view, size, camera, env);
    let cmd = encoder.finish();
    headless.renderer_mut().queue().submit([cmd]);
    let cpu_ms = cpu_begin.elapsed().as_secs_f64() * 1000.0;
    headless.renderer_mut().device().poll(wgpu::PollType::wait_indefinitely()).unwrap();
    cpu_ms
}

fn run_scenario(
    headless: &mut Headless,
    camera: &Camera,
    env: &Environment,
    label: &str,
    enhancements: Enhancements,
    post: PostProcessSettings,
    frames: usize,
) {
    headless.set_enhancements(enhancements);
    headless.renderer_mut().set_postprocess(post).unwrap();
    // Warmup
    for _ in 0..3 {
        render_gpu_only(headless, camera, env);
    }
    // Capture 1 frame for hash / visual parity verification
    let rgba = headless.render(camera, env).unwrap();
    let hash = fnv1a(&rgba);
    let mut parity = String::new();
    if let Ok(dir) = std::env::var("KILLER_REF_DIR") {
        let path = PathBuf::from(&dir).join(format!("{label}.rgba"));
        if std::env::var("KILLER_SAVE_REF").as_deref() == Ok("1") {
            let _ = std::fs::create_dir_all(&dir);
            std::fs::write(&path, &rgba).unwrap();
            parity = " | saved ref".into();
        } else if let Ok(ref_bytes) = std::fs::read(&path) {
            let (max_d, mean_d, pct) = diff_rgba(&ref_bytes, &rgba);
            parity = format!(" | diff max={max_d} mean={mean_d:.3} exact={pct:.2}%");
        }
    }

    // Measure pure GPU+CPU render time (no CPU readback)
    let mut cpu_total = 0.0;
    let begin = Instant::now();
    for _ in 0..frames {
        cpu_total += render_gpu_only(headless, camera, env);
    }
    let total_ms = begin.elapsed().as_secs_f64() * 1000.0 / frames as f64;
    let cpu_ms = cpu_total / frames as f64;
    let fps = 1000.0 / total_ms;
    let (w, h) = headless.size();
    let draws = headless.renderer_mut().visible_draw_count(camera, w as f32 / h as f32);
    eprintln!(
        "[close_zoom_bench] {label:<24} {total_ms:6.2} ms (cpu {cpu_ms:5.2}) | {fps:6.1} FPS | draws {draws:4} | hash {hash:016x}{parity}"
    );
}

#[test]
#[ignore]
fn close_zoom_overdraw_profile() {
    let root = PathBuf::from(std::env::var_os("KILLER_CLIENT_DIR").expect("KILLER_CLIENT_DIR"));
    let tile = std::env::var("KILLER_TILE").unwrap_or_else(|_| "22_22".into());
    let frames: usize = std::env::var("KILLER_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(20);
    let effect_copies: usize = std::env::var("KILLER_FX_COPIES").ok().and_then(|v| v.parse().ok()).unwrap_or(6);
    let (width, height) = std::env::var("KILLER_SIZE")
        .ok()
        .and_then(|value| value.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))))
        .unwrap_or((3840, 2160));

    let mut client = Client::open(&root).unwrap();
    let loaded = client.load_level(&tile).unwrap();
    let options = ClientOptions::load(&mut client).unwrap();
    let scene = build_scene_with(&mut client, &loaded.level, &options, Neighbours::default());
    let start = loaded
        .level
        .actors
        .iter()
        .find(|a| a.class.eq_ignore_ascii_case("PlayerStart"))
        .map(|a| Vec3::from(a.placement.location))
        .unwrap();
    let timeenv = TimeEnv::load(&mut client, 0).unwrap();
    let parts = armor_parts(&mut client);

    let mut bank = TextureBank::new();
    for draw in &scene.draws {
        for path in draw.material.texture_paths() {
            bank.texture(client.catalog(), path);
        }
        if let Some(mask) = &draw.mask {
            bank.alpha_map(client.catalog(), mask);
        }
    }

    let Ok(mut headless) = Headless::new(width, height) else { return };
    {
        let mut source = BankSource { bank: &mut bank, catalog: client.catalog() };
        headless.renderer_mut().clear();
        headless.renderer_mut().add_tile(&tile, &scene, &mut source);
    }

    // Place 4 fighters right in front of the camera (close PvP clash)
    let mut instances = Vec::new();
    for part in &parts {
        let mesh = load_part(&mut client, part).unwrap();
        let mut source = BankSource { bank: &mut bank, catalog: client.catalog() };
        let id = headless.renderer_mut().upload_character(&mesh, &mut source);
        let (center, radius) = killer_assets::scene::transform::sphere(mesh.bounding_sphere, mesh.local);
        let palette: std::sync::Arc<[Mat4]> = vec![Mat4::IDENTITY; mesh.bones.len()].into();
        for p in 0..4 {
            let offset = vec3((p as f32 - 1.5) * 35.0, (p % 2) as f32 * 30.0, 0.0);
            let pos = start + offset;
            let model = Mat4::from_translation(pos);
            let world = model * mesh.local;
            let world_center = model.transform_point3(center);
            instances.push(CharacterInstance {
                overlay: [0.0; 4],
                actor_id: 2000 + p,
                actor_position: pos,
                collision_height: 22.0,
                shadow_caster: true,
                light_sphere: world_center.extend(radius).to_array(),
                mesh: id,
                world,
                palette: palette.clone(),
                zone: 0,
                ambient: [0; 3],
                sun_affect: true,
                lights: Vec::new(),
                pawn_lights: Vec::new(),
            });
        }
    }
    headless.renderer_mut().set_instances(&instances);
    headless.renderer_mut().set_view_target(Some(start));

    let env = Environment::from_time(&timeenv, 12.0);
    let ini = killer_ui::ini::parse_ini(ENV_INT_FIXTURE);
    let post_off = PostProcessSettings::read(0, false, &ini);
    let post_glow = PostProcessSettings::read(1, false, &ini);
    let post_hdr = PostProcessSettings::read(5, false, &ini);

    let far_cam = Camera {
        eye: start + vec3(-450.0, -450.0, 260.0),
        target: start + vec3(0.0, 0.0, 35.0),
        fov_x_deg: 75.0,
        near: 10.0,
        far: 60000.0,
    };
    let close_cam = Camera {
        eye: start + vec3(0.0, -95.0, 55.0),
        target: start + vec3(0.0, 10.0, 35.0),
        fov_x_deg: 75.0,
        near: 10.0,
        far: 60000.0,
    };

    eprintln!(
        "[close_zoom_bench] tile={tile} size={width}x{height} ({:.1}M px) fx_copies={effect_copies} frames={frames}",
        (width as f64 * height as f64) / 1e6
    );

    // 1. Baseline without combat effects
    run_scenario(&mut headless, &far_cam, &env, "far_no_fx", Enhancements::default(), post_off, frames);
    run_scenario(&mut headless, &close_cam, &env, "close_no_fx", Enhancements::default(), post_off, frames);
    run_scenario(
        &mut headless,
        &close_cam,
        &env,
        "close_no_fx_msaa4",
        Enhancements { multisample: 4, ..Default::default() },
        post_off,
        frames,
    );
    run_scenario(&mut headless, &close_cam, &env, "close_no_fx_glow", Enhancements::default(), post_glow, frames);
    run_scenario(&mut headless, &close_cam, &env, "close_no_fx_hdr", Enhancements::default(), post_hdr, frames);

    // 2. Spawn heavy real L2 skill/soulshot/aura emitters right at the clash point
    let fx_classes = [
        "LineageEffect.e_u004_a",
        "LineageEffect.e_u091_a",
        "LineageEffect.m_u001_a",
        "LineageEffect.m_u044_b",
        "LineageEffect.e_u001_a",
        "LineageEffect.e_u002_a",
        "LineageEffect.e_u003_a",
        "LineageEffect.s_u013_a",
    ];
    let mut loaded_fx = 0usize;
    let mut spawned = Vec::new();
    for &class in &fx_classes {
        let Some(emitter) = client.emitter_class(class) else { continue };
        let asset = effect_asset(&mut client, &emitter, &options);
        for copy in 0..effect_copies {
            let mut source = BankSource { bank: &mut bank, catalog: client.catalog() };
            let id = headless.renderer_mut().add_effect(&asset, &mut source);
            let jitter = vec3(((copy % 3) as f32 - 1.0) * 18.0, ((copy / 3) as f32 - 0.5) * 18.0, 28.0);
            headless.renderer_mut().place_effect(
                id,
                EffectPlacement { location: start + jitter, rotation: [0, 0, 0], zone: 0, visible: true },
            );
            spawned.push(id);
        }
        loaded_fx += 1;
    }
    // Advance simulation to peak burst, then freeze time so all frames render the exact same peak explosion
    let mut t = 0.0f32;
    for _ in 0..8 {
        t += 0.06;
        headless.renderer_mut().set_time(t);
        render_gpu_only(&mut headless, &close_cam, &env);
    }
    eprintln!("[close_zoom_bench] spawned {} effects ({loaded_fx} classes x {effect_copies}) at t={t:.2}s", spawned.len());

    run_scenario(&mut headless, &far_cam, &env, "far_heavy_fx", Enhancements::default(), post_off, frames);
    run_scenario(&mut headless, &close_cam, &env, "close_heavy_fx", Enhancements::default(), post_off, frames);
    run_scenario(
        &mut headless,
        &close_cam,
        &env,
        "close_heavy_fx_msaa4",
        Enhancements { multisample: 4, ..Default::default() },
        post_off,
        frames,
    );
    run_scenario(&mut headless, &close_cam, &env, "close_heavy_fx_glow", Enhancements::default(), post_glow, frames);
    run_scenario(&mut headless, &close_cam, &env, "close_heavy_fx_hdr", Enhancements::default(), post_hdr, frames);
    run_scenario(
        &mut headless,
        &close_cam,
        &env,
        "close_heavy_fx_msaa4_glow",
        Enhancements { multisample: 4, ..Default::default() },
        post_glow,
        frames,
    );
    run_scenario(
        &mut headless,
        &close_cam,
        &env,
        "close_heavy_fx_soft",
        Enhancements { multisample: 4, soft_particles: true, ..Default::default() },
        post_off,
        frames,
    );
}

#[test]
#[ignore]
fn close_zoom_diag() {
    let root = PathBuf::from(std::env::var_os("KILLER_CLIENT_DIR").expect("KILLER_CLIENT_DIR"));
    let (width, height) = (5120, 2160);
    let mut client = Client::open(&root).unwrap();
    let options = ClientOptions::load(&mut client).unwrap();
    let mut bank = TextureBank::new();
    let Ok(mut headless) = Headless::new(width, height) else { return };
    let start = vec3(0.0, 0.0, 0.0);
    let env = Environment::default();
    let close_cam = Camera {
        eye: start + vec3(0.0, -95.0, 55.0),
        target: start + vec3(0.0, 10.0, 35.0),
        fov_x_deg: 75.0,
        near: 10.0,
        far: 60000.0,
    };
    let fx_classes = [
        "LineageEffect.e_u004_a",
        "LineageEffect.e_u091_a",
        "LineageEffect.m_u001_a",
        "LineageEffect.m_u044_b",
        "LineageEffect.e_u001_a",
        "LineageEffect.e_u002_a",
        "LineageEffect.e_u003_a",
        "LineageEffect.s_u013_a",
    ];
    let ini = killer_ui::ini::parse_ini(ENV_INT_FIXTURE);
    let post_off = PostProcessSettings::read(0, false, &ini);
    for &class in &fx_classes {
        let Some(emitter) = client.emitter_class(class) else { continue };
        let asset = effect_asset(&mut client, &emitter, &options);
        let mut ids = Vec::new();
        for copy in 0..6 {
            let mut source = BankSource { bank: &mut bank, catalog: client.catalog() };
            let id = headless.renderer_mut().add_effect(&asset, &mut source);
            let jitter = vec3(((copy % 3) as f32 - 1.0) * 18.0, ((copy / 3) as f32 - 0.5) * 18.0, 28.0);
            headless.renderer_mut().place_effect(
                id,
                EffectPlacement { location: start + jitter, rotation: [0, 0, 0], zone: 0, visible: true },
            );
            ids.push(id);
        }
        let mut t = 0.0f32;
        for _ in 0..8 {
            t += 0.06;
            headless.renderer_mut().set_time(t);
            render_gpu_only(&mut headless, &close_cam, &env);
        }
        // Inspect sprite emitters
        let total_max: u32 = asset.definition.sprites.iter().map(|s| s.max_particles).sum();
        let kinds: Vec<String> = asset.definition.sprites.iter().zip(&asset.parts).map(|(s, p)| {
            let k = if s.mesh.is_some() { "M" } else if s.beam.is_some() { "B" } else if s.ribbon.is_some() { "R" } else { "S" };
            let tris: usize = p.draws.iter().map(|d| d.indices.len() / 3).sum();
            let st: usize = p.draws.iter().map(|d| d.material.stages.len()).sum();
            let passes: usize = p.draws.iter().map(|d| d.material.passes.len()).sum();
            let own = s.mesh.as_ref().is_some_and(|m| m.own_blend);
            format!("{k}({:?},max={},at={}:{},tris={},st={},p={},own={})", s.draw_style, s.max_particles, s.alpha_test, s.alpha_ref, tris, st, passes, own)
        }).collect();
        headless.set_enhancements(Enhancements::default());
        headless.renderer_mut().set_postprocess(post_off).unwrap();
        for _ in 0..2 { render_gpu_only(&mut headless, &close_cam, &env); }
        let mut cpu_sum = 0.0;
        let begin = Instant::now();
        let frames = 10;
        for _ in 0..frames { cpu_sum += render_gpu_only(&mut headless, &close_cam, &env); }
        let ms = begin.elapsed().as_secs_f64() * 1000.0 / frames as f64;
        let cpu = cpu_sum / frames as f64;
        // Also measure exact screen-space area covered by particle geometry (overdraw in megapixels)
        let vp = close_cam.view_proj(width as f32 / height as f32);
        let mut active_p = 0usize;
        let mut invisible_p = 0usize;
        let mut total_tris = 0usize;
        let mut total_mpix = 0.0f64;
        let mut sys = killer_render::particles::ParticleSystem::new(&asset.definition, 1);
        sys.actor.location = (start + vec3(0.0, 0.0, 28.0)).to_array();
        for _ in 0..8 {
            sys.age(0.06);
            sys.tick(0.06, true, &asset, &mut killer_render::particles::EmptyWorld);
        }
        let sview = killer_render::particles::SpriteView::new(&close_cam, width as f32 / height as f32);
        let proj = |p: Vec3| -> Option<glam::Vec2> {
            let c = vp * p.extend(1.0);
            if c.w <= 1.0 { return None; }
            Some(glam::vec2((c.x / c.w * 0.5 + 0.5) * width as f32, (0.5 - c.y / c.w * 0.5) * height as f32))
        };
        for (i, part) in asset.parts.iter().enumerate() {
            let def = &sys.sprites[i];
            let st = &sys.states[i];
            for p in st.particles[..st.active].iter().filter(|p| p.alive()) {
                active_p += 1;
                if p.color[0] == 0 && p.color[1] == 0 && p.color[2] == 0 { invisible_p += 1; }
                if def.mesh.is_some() {
                    let m = killer_render::particles::mesh_matrix(def, &sys.actor, p);
                    for d in &part.draws {
                        total_tris += d.indices.len() / 3;
                        for tri in d.indices.chunks_exact(3) {
                            let v0 = m.transform_point3(Vec3::from(d.vertices[tri[0] as usize].position));
                            let v1 = m.transform_point3(Vec3::from(d.vertices[tri[1] as usize].position));
                            let v2 = m.transform_point3(Vec3::from(d.vertices[tri[2] as usize].position));
                            if let (Some(a), Some(b), Some(c)) = (proj(v0), proj(v1), proj(v2)) {
                                let area = 0.5 * ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)).abs() as f64;
                                total_mpix += area.min((width as f64) * (height as f64)) / 1e6;
                            }
                        }
                    }
                } else if def.beam.is_none() && def.ribbon.is_none() {
                    let vs = killer_render::particles::sprite_vertices(def, &sys.actor, p, &sview);
                    total_tris += 2;
                    for tri in [[0, 1, 2], [1, 3, 2]] {
                        if let (Some(a), Some(b), Some(c)) = (proj(Vec3::from(vs[tri[0]].position)), proj(Vec3::from(vs[tri[1]].position)), proj(Vec3::from(vs[tri[2]].position))) {
                            let area = 0.5 * ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y)).abs() as f64;
                            total_mpix += area.min((width as f64) * (height as f64)) / 1e6;
                        }
                    }
                }
            }
        }
        // Multiply by 6 copies
        let copies_mpix = total_mpix * 6.0;
        let overdraw = copies_mpix / ((width as f64 * height as f64) / 1e6);
        // Inspect empty border fraction of sprite textures in this effect
        let mut tex_areas = Vec::new();
        for (i, part) in asset.parts.iter().enumerate() {
            let def = &sys.sprites[i];
            if def.mesh.is_none()
                && def.beam.is_none()
                && def.ribbon.is_none()
                && let Some(d) = part.draws.first()
                && let Some(path) = d.material.texture_paths().into_iter().next()
            {
                let td = bank.texture(client.catalog(), path);
                let rgba = if td.format == killer_assets::textures::TextureFormatKind::Rgba8 {
                    td.mips.first().cloned().unwrap_or_default()
                } else if let Some(first) = td.mips.first() {
                    let fmt = match td.format {
                        killer_assets::textures::TextureFormatKind::Bc1 => ue2_assets::TextureFormat::Dxt1,
                        killer_assets::textures::TextureFormatKind::Bc2 => ue2_assets::TextureFormat::Dxt3,
                        killer_assets::textures::TextureFormatKind::Bc3 => ue2_assets::TextureFormat::Dxt5,
                        killer_assets::textures::TextureFormatKind::Rgba8 => ue2_assets::TextureFormat::Rgba8,
                    };
                    ue2_assets::decode_rgba(fmt, &ue2_assets::Mip { width: td.width, height: td.height, data: first }, None).unwrap_or_default()
                } else {
                    Vec::new()
                };
                let (w, h) = (td.width as usize, td.height as usize);
                if rgba.len() == w * h * 4 && w > 0 && h > 0 {
                    let check_alpha = def.draw_style == ue2_level::DrawStyle::AlphaBlend;
                    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0usize, 0usize);
                    let mut nonzero = 0usize;
                    for y in 0..h {
                        for x in 0..w {
                            let p = &rgba[(y * w + x) * 4..][..4];
                            let vis = if check_alpha { p[3] > 0 } else { (p[0] | p[1] | p[2]) > 0 && (!def.alpha_test || p[3] > def.alpha_ref as u8) };
                            if vis {
                                nonzero += 1;
                                x0 = x0.min(x); y0 = y0.min(y); x1 = x1.max(x); y1 = y1.max(y);
                            }
                        }
                    }
                    let bbox_pct = if x1 >= x0 { ((x1 - x0 + 1) * (y1 - y0 + 1)) as f64 * 100.0 / (w * h) as f64 } else { 0.0 };
                    let nz_pct = nonzero as f64 * 100.0 / (w * h) as f64;
                    tex_areas.push(format!("{w}x{h}:bbox={bbox_pct:.0}%/nz={nz_pct:.0}%"));
                }
            }
        }
        eprintln!("[diag] {class:<22} {ms:6.2} ms (cpu {cpu:4.2}) | active={active_p:3} zero_rgb={invisible_p:2} tris={:4} | est_raster={copies_mpix:6.1} Mpix ({overdraw:4.1}x) | {}", total_tris * 6, tex_areas.join(" "));
        let _ = kinds;
        let _ = total_max;
        for id in ids { headless.renderer_mut().remove_effect(id); }
    }
}

