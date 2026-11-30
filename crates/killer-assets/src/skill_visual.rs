//! Reader of the Interlude client's `animations/skill.usk`, named by the `visual_effect` column of `skillgrp.dat`
//! (`skill.wh.1012`: package, group, object). A `SkillVisualEffect` of `Engine.u` holds one `*Actions` array per
//! phase; each element is a tagged property list (`Action` object, int `SpecificStage`).
//! Every action of the real file is a `SkillAction_LocateEffect`; other `SkillAction` subclasses of the game DLL
//! (`SkillAction_SwordTrail`) are skipped with a warning. The class defaults of `Engine.u` are zero except
//! `bRelativeToCylinder = true`.

use std::collections::HashMap;
use std::io;
use std::path::Path;

use ue2_assets::{Property, find, object_properties};
use ue2_package::{Export, ObjectRef, Package};

const PACKAGE_NAME: &str = "skill";

/// `EAttachMethod` of `Engine.u`.
#[allow(non_camel_case_types, reason = "the variants spell the EAttachMethod members of Engine.u")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AttachOn {
    #[default]
    EAM_None = 0,
    EAM_RH = 1,
    EAM_LH = 2,
    EAM_BoneSpecified = 3,
    EAM_AliasSpecified = 4,
    EAM_Trail = 5,
    EAM_RF = 6,
    EAM_LF = 7,
}

impl AttachOn {
    fn from_byte(value: u8) -> Self {
        match value {
            0 => Self::EAM_None,
            1 => Self::EAM_RH,
            2 => Self::EAM_LH,
            3 => Self::EAM_BoneSpecified,
            4 => Self::EAM_AliasSpecified,
            5 => Self::EAM_Trail,
            6 => Self::EAM_RF,
            7 => Self::EAM_LF,
            other => {
                log::warn!("skill.usk: EAttachMethod desconhecido {other}");
                Self::EAM_None
            }
        }
    }
}

/// The `SkillActionInfo` struct of `Engine.u`.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillActionRef {
    pub locate_effect: LocateEffect,
    pub specific_stage: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LocateEffect {
    /// `EffectClass`, e.g. `LineageEffect.el_wind_strike_pr`.
    pub effect_class: String,
    pub attach_on: AttachOn,
    pub offset: [f32; 3],
    pub spawn_on_target: bool,
    pub on_multi_target: bool,
    pub size_scale: bool,
    pub spawn_delay: f32,
    pub relative_to_cylinder: bool,
    pub attach_bone_name: Option<String>,
    pub absolute: bool,
    pub use_character_rotation: bool,
}

impl Default for LocateEffect {
    fn default() -> Self {
        Self {
            effect_class: String::new(),
            attach_on: AttachOn::EAM_None,
            offset: [0.0; 3],
            spawn_on_target: false,
            on_multi_target: false,
            size_scale: false,
            spawn_delay: 0.0,
            relative_to_cylinder: true,
            attach_bone_name: None,
            absolute: false,
            use_character_rotation: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkillVisualEffect {
    pub desc: Option<String>,
    pub casting: Vec<SkillActionRef>,
    pub channeling: Vec<SkillActionRef>,
    /// No effect of the real file writes `PreshotActions`.
    pub preshot: Vec<SkillActionRef>,
    pub shot: Vec<SkillActionRef>,
    pub explosion: Vec<SkillActionRef>,
    pub flying_time: Option<f32>,
}

/// Keyed by the lowercased `visual_effect` path of `skillgrp.dat`; lookups ignore case.
#[derive(Debug, Default)]
pub struct SkillVisualTable {
    effects: HashMap<String, SkillVisualEffect>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("leitura do skill.usk: {0}")]
    Read(#[from] io::Error),
    #[error("decifragem do skill.usk: {0:?}")]
    Crypto(l2_crypto::Error),
    #[error("pacote do skill.usk: {0:?}")]
    Package(#[from] ue2_package::Error),
    #[error("objeto {path} do skill.usk: {error:?}")]
    Object { path: String, error: ue2_assets::Error },
}

impl SkillVisualTable {
    pub fn load(client_root: &Path) -> Result<Self, Error> {
        let path = client_root.join("animations").join("skill.usk");
        let raw = killer_platform::fs::read(&path)?;
        let plain = l2_crypto::decrypt_owned(raw, &path).map_err(Error::Crypto)?;
        Self::parse(&plain)
    }

    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        let package = Package::parse(data)?;
        let mut effects = HashMap::new();
        for (index, export) in package.exports().iter().enumerate() {
            if !package.class_name(export).eq_ignore_ascii_case("SkillVisualEffect") {
                continue;
            }
            let path = package.object_path(ObjectRef::Export(index));
            let properties = object_properties(&package, data, export)
                .map_err(|error| Error::Object { path: path.clone(), error })?;
            let effect = effect_of(&package, data, &properties, &path);
            effects.insert(format!("{PACKAGE_NAME}.{path}").to_lowercase(), effect);
        }
        Ok(Self { effects })
    }

    pub fn get(&self, visual_effect: &str) -> Option<&SkillVisualEffect> {
        self.effects.get(&visual_effect.to_lowercase())
    }

    pub fn effects(&self) -> impl Iterator<Item = (&str, &SkillVisualEffect)> {
        self.effects.iter().map(|(key, effect)| (key.as_str(), effect))
    }

    pub fn len(&self) -> usize {
        self.effects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.effects.is_empty()
    }
}

fn effect_of(package: &Package, data: &[u8], properties: &[Property<'_>], path: &str) -> SkillVisualEffect {
    let mut effect = SkillVisualEffect::default();
    for property in properties {
        let name = property.name;
        if name.eq_ignore_ascii_case("Desc") {
            effect.desc = property.name_value(package).map(str::to_owned);
        } else if name.eq_ignore_ascii_case("FlyingTime") {
            effect.flying_time = property.float();
        } else if let Some(elements) = property.structs(package) {
            fill_phase(&mut effect, name, elements, package, data, path);
        }
    }
    effect
}

fn fill_phase(
    effect: &mut SkillVisualEffect,
    name: &str,
    elements: Vec<Vec<Property<'_>>>,
    package: &Package,
    data: &[u8],
    path: &str,
) {
    let slot = if name.eq_ignore_ascii_case("CastingActions") {
        &mut effect.casting
    } else if name.eq_ignore_ascii_case("ChannelingActions") {
        &mut effect.channeling
    } else if name.eq_ignore_ascii_case("PreshotActions") {
        &mut effect.preshot
    } else if name.eq_ignore_ascii_case("ShotActions") {
        &mut effect.shot
    } else if name.eq_ignore_ascii_case("ExplosionActions") {
        &mut effect.explosion
    } else {
        return;
    };
    *slot = elements.iter().filter_map(|element| action_of(package, element, data, path)).collect();
}

fn action_of(package: &Package, element: &[Property<'_>], data: &[u8], path: &str) -> Option<SkillActionRef> {
    let reference = find(element, "Action").and_then(|action| action.object(package))?;
    let locate_effect = match reference {
        ObjectRef::Export(index)
            if package.class_name(&package.exports()[index]).eq_ignore_ascii_case("SkillAction_LocateEffect") =>
        {
            parse_locate_effect(package, data, &package.exports()[index])
        }
        ObjectRef::Export(index) => {
            let class = package.class_name(&package.exports()[index]);
            log::warn!("skill.usk: {path}: ação {} ({class}) sem leitor, ignorada", package.object_name(reference));
            None
        }
        reference => {
            log::warn!("skill.usk: {path}: ação {reference:?} sem leitor, ignorada");
            None
        }
    }?;
    let specific_stage = find(element, "SpecificStage").and_then(Property::int).unwrap_or(0);
    Some(SkillActionRef { locate_effect, specific_stage })
}

fn parse_locate_effect(package: &Package, data: &[u8], export: &Export) -> Option<LocateEffect> {
    let Ok(properties) = object_properties(package, data, export) else {
        log::warn!("skill.usk: objeto {} sem propriedades legíveis", package.name(export.name));
        return None;
    };
    let mut action = LocateEffect::default();
    for property in &properties {
        let name = property.name;
        if name.eq_ignore_ascii_case("EffectClass") {
            action.effect_class = match property.object(package) {
                Some(ObjectRef::Null) => String::new(),
                Some(reference) => package.object_path(reference),
                None => action.effect_class.clone(),
            };
        } else if name.eq_ignore_ascii_case("AttachOn") {
            action.attach_on = property.byte().map_or(AttachOn::EAM_None, AttachOn::from_byte);
        } else if name.eq_ignore_ascii_case("offset") {
            action.offset = property.vector().unwrap_or(action.offset);
        } else if name.eq_ignore_ascii_case("AttachBoneName") {
            action.attach_bone_name =
                property.name_value(package).map(str::to_owned).filter(|bone| !bone.eq_ignore_ascii_case("None"));
        } else if name.eq_ignore_ascii_case("SpawnDelay") {
            action.spawn_delay = property.float().unwrap_or(0.0);
        } else if name.eq_ignore_ascii_case("bOnMultiTarget") {
            action.on_multi_target = property.bool().unwrap_or(false);
        } else if name.eq_ignore_ascii_case("bAbsolute") {
            action.absolute = property.bool().unwrap_or(false);
        } else if name.eq_ignore_ascii_case("bUseCharacterRotation") {
            action.use_character_rotation = property.bool().unwrap_or(false);
        } else if name.eq_ignore_ascii_case("bRelativeToCylinder") {
            action.relative_to_cylinder = property.bool().unwrap_or(true);
        } else if name.eq_ignore_ascii_case("bSpawnOnTarget") {
            action.spawn_on_target = property.bool().unwrap_or(false);
        } else if name.eq_ignore_ascii_case("bSizeScale") {
            action.size_scale = property.bool().unwrap_or(false);
        }
    }
    Some(action)
}
#[cfg(test)]
mod tests {
    use super::*;

    const BYTE: u8 = 1;
    const INT: u8 = 2;
    const FLOAT: u8 = 4;
    const OBJECT: u8 = 5;
    const ARRAY: u8 = 9;
    const STRUCT: u8 = 10;
    const CLASS_KIND: u8 = 8;

    const NAMES: [&str; 37] = [
        "None",
        "SkillVisualEffect",
        "SkillAction_LocateEffect",
        "SkillAction_SwordTrail",
        "Engine",
        "Core",
        "Class",
        "Package",
        "LineageEffect",
        "Effect",
        "wh_heal_ca",
        "Vector",
        "offset",
        "Desc",
        "CastingActions",
        "ShotActions",
        "FlyingTime",
        "AttachOn",
        "AttachBoneName",
        "bAbsolute",
        "SpawnDelay",
        "bUseCharacterRotation",
        "bRelativeToCylinder",
        "bSpawnOnTarget",
        "bSizeScale",
        "bOnMultiTarget",
        "SpecificStage",
        "Action",
        "EffectClass",
        "half",
        "1012",
        "401",
        "trails",
        "trail",
        "defaults",
        "locates",
        "poison",
    ];

    fn index(name: &str) -> usize {
        NAMES.iter().position(|known| *known == name).unwrap_or_else(|| panic!("nome do fixture {name}"))
    }

    /// Compact index of `ue2-core`: 6 bits on the first byte (0x80 signs, 0x40 continues), then 7 per byte.
    fn compact(value: i32) -> Vec<u8> {
        let (negative, magnitude) = (value < 0, value.unsigned_abs());
        let mut out = Vec::new();
        let mut more = magnitude > 0x3F;
        out.push(((magnitude & 0x3F) as u8) | (u8::from(more) * 0x40) | (u8::from(negative) * 0x80));
        let mut rest = magnitude >> 6;
        while more {
            more = rest >> 7 > 0;
            let mut byte = (rest & 0x7F) as u8;
            if more {
                byte |= 0x80;
            }
            out.push(byte);
            rest >>= 7;
        }
        out
    }

    fn name_entry(name: &str) -> Vec<u8> {
        let mut out = compact(name.len() as i32 + 1);
        out.extend_from_slice(name.as_bytes());
        out.push(0);
        out.extend_from_slice(&0u32.to_le_bytes());
        out
    }

    fn name_value(name: &str, value: &str) -> Vec<u8> {
        let mut out = compact(index(name) as i32);
        out.push(0x06);
        out.extend(compact(index(value) as i32));
        out
    }

    /// A bool carries its value in the high bit of the tag and has no value bytes.
    fn bool_value(name: &str, value: bool) -> Vec<u8> {
        let mut out = compact(index(name) as i32);
        out.push(if value { 0x83 } else { 0x03 });
        out
    }

    fn float_value(name: &str, value: f32) -> Vec<u8> {
        let mut out = compact(index(name) as i32);
        out.push((2 << 4) | FLOAT);
        out.extend_from_slice(&value.to_le_bytes());
        out
    }

    fn byte_value(name: &str, value: u8) -> Vec<u8> {
        let mut out = compact(index(name) as i32);
        out.push(BYTE);
        out.push(value);
        out
    }

    /// The real file gives every object reference of these structs a two-byte window.
    fn class_value(name: &str, reference: i32) -> Vec<u8> {
        let mut out = compact(index(name) as i32);
        out.push((1 << 4) | CLASS_KIND);
        out.extend(object_window(reference));
        out
    }

    fn object_window(value: i32) -> Vec<u8> {
        let mut out = compact(value);
        out.resize(2, 0);
        out
    }

    fn vector_value(name: &str, vector: [f32; 3]) -> Vec<u8> {
        let mut out = compact(index(name) as i32);
        out.push((3 << 4) | STRUCT);
        out.extend(compact(index("Vector") as i32));
        for axis in vector {
            out.extend_from_slice(&axis.to_le_bytes());
        }
        out
    }

    fn element(action: i32, stage: i32) -> Vec<u8> {
        let mut out = compact(index("Action") as i32);
        out.push((1 << 4) | OBJECT);
        out.extend(object_window(action));
        out.extend(compact(index("SpecificStage") as i32));
        out.push((2 << 4) | INT);
        out.extend_from_slice(&stage.to_le_bytes());
        out.push(0);
        out
    }

    fn actions_array(name: &str, elements: &[(i32, i32)]) -> Vec<u8> {
        let mut payload = compact(elements.len() as i32);
        for (action, stage) in elements {
            payload.extend(element(*action, *stage));
        }
        let mut out = compact(index(name) as i32);
        out.push((5 << 4) | ARRAY);
        out.push(payload.len() as u8);
        out.extend(payload);
        out
    }

    struct Exported {
        class: i32,
        outer: i32,
        name: usize,
        serial: Vec<u8>,
    }

    impl Exported {
        fn null(name: usize) -> Self {
            Self { class: 0, outer: 0, name, serial: Vec::new() }
        }

        fn class(class: i32, outer: i32, name: usize, serial: Vec<u8>) -> Self {
            Self { class, outer, name, serial }
        }
    }

    fn package_bytes(imports: &[([usize; 2], i32, usize)], exports: &[Exported]) -> Vec<u8> {
        let mut names_blob = Vec::new();
        for name in NAMES {
            names_blob.extend(name_entry(name));
        }
        let mut serial = Vec::new();
        let mut serial_offsets = Vec::new();
        for exported in exports {
            serial_offsets.push(serial.len());
            serial.extend_from_slice(&exported.serial);
        }
        let mut exports_blob = Vec::new();
        for (exported, serial_offset) in exports.iter().zip(&serial_offsets) {
            exports_blob.extend(compact(exported.class));
            exports_blob.extend(compact(0)); // super class
            exports_blob.extend_from_slice(&exported.outer.to_le_bytes());
            exports_blob.extend(compact(exported.name as i32));
            exports_blob.extend_from_slice(&0u32.to_le_bytes()); // flags
            exports_blob.extend(compact(exported.serial.len() as i32));
            if !exported.serial.is_empty() {
                // serial offsets are absolute: header, names, then the serial bytes
                exports_blob.extend(compact((12 + 24 + names_blob.len() + serial_offset) as i32));
            }
        }
        let mut imports_blob = Vec::new();
        for ([class_package, class_name], outer, name) in imports {
            imports_blob.extend(compact(*class_package as i32));
            imports_blob.extend(compact(*class_name as i32));
            imports_blob.extend_from_slice(&outer.to_le_bytes());
            imports_blob.extend(compact(*name as i32));
        }
        let name_offset = 12 + 24;
        let export_offset = name_offset + names_blob.len() + serial.len();
        let import_offset = export_offset + exports_blob.len();
        let mut header = 0x9E2A83C1u32.to_le_bytes().to_vec();
        header.extend_from_slice(&123u16.to_le_bytes());
        header.extend_from_slice(&28u16.to_le_bytes());
        header.extend_from_slice(&0u32.to_le_bytes());
        header.extend_from_slice(&(NAMES.len() as u32).to_le_bytes());
        header.extend_from_slice(&(name_offset as u32).to_le_bytes());
        header.extend_from_slice(&(exports.len() as u32).to_le_bytes());
        header.extend_from_slice(&(export_offset as u32).to_le_bytes());
        header.extend_from_slice(&(imports.len() as u32).to_le_bytes());
        header.extend_from_slice(&(import_offset as u32).to_le_bytes());
        [header.as_slice(), &names_blob, &serial, &exports_blob, &imports_blob].concat()
    }

    fn fixture() -> Vec<u8> {
        let healed = index("wh_heal_ca");
        let imports: [([usize; 2], i32, usize); 5] = [
            ([index("Engine"), index("Class")], 0, index("SkillVisualEffect")),
            ([index("Engine"), index("Class")], 0, index("SkillAction_LocateEffect")),
            ([index("Engine"), index("Class")], 0, index("SkillAction_SwordTrail")),
            ([index("Core"), index("Package")], 0, index("LineageEffect")),
            ([index("LineageEffect"), index("Effect")], -4, healed),
        ];
        let (group, _cure, trail, defaults, locates, _judgement) = (0usize, 1usize, 2usize, 3usize, 4usize, 5usize);
        let element_defaults = [(defaults as i32 + 1, 0)];
        let mut defaults_serial = class_value("EffectClass", -5);
        defaults_serial.push(0);
        let mut locates_serial = class_value("EffectClass", -5);
        locates_serial.extend(byte_value("AttachOn", 3));
        locates_serial.extend(name_value("AttachBoneName", "trails"));
        locates_serial.extend(bool_value("bAbsolute", true));
        locates_serial.extend(float_value("SpawnDelay", 2.5));
        locates_serial.extend(bool_value("bUseCharacterRotation", true));
        locates_serial.extend(vector_value("offset", [1.0, -1.0, 0.5]));
        locates_serial.extend(bool_value("bRelativeToCylinder", false));
        locates_serial.extend(bool_value("bSpawnOnTarget", true));
        locates_serial.extend(bool_value("bSizeScale", true));
        locates_serial.extend(bool_value("bOnMultiTarget", true));
        locates_serial.push(0);
        let mut cure_serial = name_value("Desc", "poison");
        cure_serial.extend(actions_array("CastingActions", &element_defaults));
        cure_serial.push(0);
        let casting = [(locates as i32 + 1, 7), (defaults as i32 + 1, 0), (trail as i32 + 1, 0)];
        let mut judgement_serial = actions_array("CastingActions", &casting);
        judgement_serial.extend(actions_array("ShotActions", &[(locates as i32 + 1, 7)]));
        judgement_serial.extend(float_value("FlyingTime", 3.5));
        judgement_serial.push(0);
        let exports = [
            Exported::null(index("half")),
            Exported::class(-1, group as i32 + 1, index("1012"), cure_serial),
            Exported::class(-3, group as i32 + 1, index("trail"), Vec::new()),
            Exported::class(-2, group as i32 + 1, index("defaults"), defaults_serial),
            Exported::class(-2, group as i32 + 1, index("locates"), locates_serial),
            Exported::class(-1, group as i32 + 1, index("401"), judgement_serial),
        ];
        package_bytes(&imports, &exports)
    }

    #[test]
    fn bytes_that_are_not_a_package_fail_to_parse() {
        assert!(matches!(SkillVisualTable::parse(&[1u8, 2, 3, 4]), Err(Error::Package(_))));
    }

    #[test]
    fn effects_are_keyed_by_the_lowercase_package_group_and_object() {
        let table = SkillVisualTable::parse(&fixture()).unwrap();
        assert_eq!(table.len(), 2);
        assert!(table.get("skill.half.1012").is_some());
        assert!(table.get("skill.half.401").is_some());
        assert!(table.get("skill.half.trouble").is_none());
        assert!(table.get("half.1012").is_none());
    }

    #[test]
    fn an_effect_with_one_casting_action_keeps_the_defaults_of_engine_u() {
        let table = SkillVisualTable::parse(&fixture()).unwrap();
        let cure = table.get("SKILL.HALF.1012").expect("skill.half.1012");
        assert_eq!(cure.desc.as_deref(), Some("poison"));
        assert_eq!(cure.flying_time, None);
        assert!(cure.shot.is_empty() && cure.explosion.is_empty() && cure.channeling.is_empty());
        assert!(cure.preshot.is_empty());
        assert_eq!(cure.casting.len(), 1);
        assert_eq!(cure.casting[0].specific_stage, 0);
        assert_eq!(
            cure.casting[0].locate_effect,
            LocateEffect { effect_class: "LineageEffect.wh_heal_ca".to_owned(), ..LocateEffect::default() }
        );
    }

    #[test]
    fn the_judgement_effect_decodes_two_casting_actions_and_skips_the_unknown_class() {
        let table = SkillVisualTable::parse(&fixture()).unwrap();
        let judgement = table.get("skill.half.401").expect("skill.half.401");
        assert_eq!(judgement.flying_time, Some(3.5));
        assert_eq!(judgement.casting.len(), 2);
        assert_eq!(judgement.shot.len(), 1);
        assert!(judgement.channeling.is_empty() && judgement.explosion.is_empty() && judgement.preshot.is_empty());
        let first = &judgement.casting[0];
        assert_eq!(first.specific_stage, 7);
        let located = &first.locate_effect;
        assert_eq!(located.effect_class, "LineageEffect.wh_heal_ca");
        assert_eq!(located.attach_on, AttachOn::EAM_BoneSpecified);
        assert_eq!(located.spawn_delay, 2.5);
        assert_eq!(located.offset, [1.0, -1.0, 0.5]);
        assert_eq!(located.attach_bone_name.as_deref(), Some("trails"));
        assert!(located.spawn_on_target && located.size_scale && located.on_multi_target);
        assert!(located.absolute && located.use_character_rotation && !located.relative_to_cylinder);
        assert_eq!(judgement.shot[0].locate_effect, *located);
        let second = &judgement.casting[1];
        assert_eq!(second.specific_stage, 0);
        assert_eq!(
            second.locate_effect,
            LocateEffect { effect_class: "LineageEffect.wh_heal_ca".to_owned(), ..LocateEffect::default() }
        );
    }
}
