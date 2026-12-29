use glam::{Mat4, Vec3, vec3};
use killer_assets::characters::{Part, load_part};
use killer_assets::client::Client;
use killer_assets::options::ClientOptions;
use killer_assets::scene::{Neighbours, build_scene_with};
use killer_assets::textures::{BankSource, TextureBank};
use killer_assets::timeenv::TimeEnv;
use killer_render::camera::Camera;
use killer_render::environment::Environment;
use killer_render::headless::Headless;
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

fn run_scenario(
    headless: &mut Headless,
    camera: &Camera,
    env: &Environment,
    label: &str,
    enhancements: Enhancements,
    frames: usize,
) -> (f64, u64) {
    headless.set_enhancements(enhancements);
    // Warmup
    let mut last_rgba = Vec::new();
    for _ in 0..3 {
        last_rgba = headless.render(camera, env).unwrap();
    }
    let hash = fnv1a(&last_rgba);
    if let Ok(path) = std::env::var("KILLER_DUMP_PREFIX") {
        let _ = std::fs::write(format!("{path}_{label}.rgba"), &last_rgba);
    }
    let begin = Instant::now();
    for _ in 0..frames {
        let _ = headless.render(camera, env).unwrap();
    }
    let ms = begin.elapsed().as_secs_f64() * 1000.0 / frames as f64;
    let fps = 1000.0 / ms;
    let (w, h) = headless.size();
    let draws = headless.renderer_mut().visible_draw_count(camera, w as f32 / h as f32);
    eprintln!(
        "[mass_pvp_bench] {label:<18} {ms:6.2} ms/frame | {fps:6.1} FPS | draws {draws:4} | hash {hash:016x}"
    );
    (ms, hash)
}

#[test]
#[ignore]
fn mass_pvp_150_players_giran() {
    let root = PathBuf::from(std::env::var_os("KILLER_CLIENT_DIR").expect("KILLER_CLIENT_DIR"));
    let tile = std::env::var("KILLER_TILE").unwrap_or_else(|_| "22_22".into());
    let player_count: usize = std::env::var("KILLER_PLAYERS").ok().and_then(|v| v.parse().ok()).unwrap_or(150);
    let frames: usize = std::env::var("KILLER_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(20);
    let (width, height) = std::env::var("KILLER_SIZE")
        .ok()
        .and_then(|value| value.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))))
        .unwrap_or((1280, 720));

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
    assert!(parts.len() >= 4, "expected armor parts, got {}", parts.len());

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

    let mut uploaded = Vec::new();
    for part in &parts {
        let mesh = load_part(&mut client, part).unwrap();
        let mut source = BankSource { bank: &mut bank, catalog: client.catalog() };
        let id = headless.renderer_mut().upload_character(&mesh, &mut source);
        let (center, radius) = killer_assets::scene::transform::sphere(mesh.bounding_sphere, mesh.local);
        let palette: std::sync::Arc<[Mat4]> = vec![Mat4::IDENTITY; mesh.bones.len()].into();
        uploaded.push((id, mesh.local, center, radius, palette));
    }

    // Place `player_count` players in rings around `start` so ~half are in front and ~half behind/around camera.
    let mut instances = Vec::with_capacity(player_count * uploaded.len());
    for p in 0..player_count {
        let ring = (p / 15) as f32;
        let idx = (p % 15) as f32;
        let angle = idx * std::f32::consts::TAU / 15.0 + ring * 0.21;
        let dist = 120.0 + ring * 110.0;
        let pos = start + vec3(angle.cos() * dist, angle.sin() * dist, 0.0);
        let model = Mat4::from_translation(pos) * Mat4::from_rotation_z(angle + std::f32::consts::PI);
        for (id, local, center, radius, palette) in &uploaded {
            let world = model * *local;
            let world_center = model.transform_point3(*center);
            instances.push(CharacterInstance {
                overlay: [0.0; 4],
                actor_id: (p as i32) + 1000,
                actor_position: pos,
                collision_height: 22.0,
                shadow_caster: true,
                light_sphere: world_center.extend(*radius).to_array(),
                mesh: *id,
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
    eprintln!(
        "[mass_pvp_bench] tile={tile} size={width}x{height} players={player_count} instances={} frames={frames}",
        instances.len()
    );

    let env = Environment::from_time(&timeenv, 12.0);
    let camera = Camera {
        eye: start + vec3(-450.0, -450.0, 220.0),
        target: start + vec3(80.0, 80.0, 35.0),
        fov_x_deg: 75.0,
        near: 10.0,
        far: 60000.0,
    };

    let default = Enhancements::default();
    let enhanced = Enhancements {
        sun_shadows: true,
        pixel_lights: true,
        ambient_occlusion: true,
        normal_maps: true,
        soft_particles: true,
        ..Enhancements::default()
    };
    let shadows_only = Enhancements { sun_shadows: true, ..Enhancements::default() };

    let only = std::env::var("KILLER_SCENARIO").unwrap_or_default();
    if only.is_empty() || only == "default" {
        run_scenario(&mut headless, &camera, &env, "default", default, frames);
    }
    if only.is_empty() || only == "shadows_only" {
        run_scenario(&mut headless, &camera, &env, "shadows_only", shadows_only, frames);
    }
    if only.is_empty() || only == "enhanced" {
        run_scenario(&mut headless, &camera, &env, "enhanced", enhanced, frames);
    }
}
