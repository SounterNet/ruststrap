//! Embeds the translations, and the Windows resources (icon, version, manifest).
//!
//! The resources are written straight to a COFF object instead of going through
//! `rc.exe` or `windres`, so no Windows SDK or MinGW is needed to build.

use std::{
    collections::BTreeMap,
    env,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#;

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const RT_VERSION: u32 = 16;
const RT_MANIFEST: u32 = 24;
const LANG_EN_US: u32 = 1033;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/lang");
    println!("cargo:rerun-if-changed=assets/logo/ruststrap.ico");
    println!("cargo:rerun-if-env-changed=RUSTSTRAP_REPOSITORY");

    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    embed_languages(&out);

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let object = out.join("resources.o");
        fs::write(&object, resource_object()).unwrap();
        println!("cargo:rustc-link-arg-bins={}", object.display());
    }
}

fn embed_languages(out: &Path) {
    let dir = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets/lang");
    let mut files: Vec<_> = fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).collect();
    files.sort();

    let mut code = String::from("pub static LANGUAGES: &[(&str, &str)] = &[\n");
    for file in files.iter().filter(|f| f.extension().is_some_and(|e| e == "json")) {
        let name = file.file_stem().unwrap().to_str().unwrap();
        writeln!(code, "    ({name:?}, include_str!({file:?})),").unwrap();
    }
    code.push_str("];\n");
    fs::write(out.join("languages.rs"), code).unwrap();
}

type Resources = BTreeMap<u32, BTreeMap<u32, Vec<u8>>>;

fn resource_object() -> Vec<u8> {
    let mut resources = Resources::new();
    add_icon(&mut resources, &fs::read("assets/logo/ruststrap.ico").unwrap());
    resources.entry(RT_VERSION).or_default().insert(1, version_info());
    resources.entry(RT_MANIFEST).or_default().insert(1, MANIFEST.as_bytes().to_vec());

    let (section, relocations) = resource_section(&resources);
    coff_object(&section, &relocations)
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

/// Splits an .ico file into one RT_ICON per image plus the group that lists them.
fn add_icon(resources: &mut Resources, ico: &[u8]) {
    let count = u16_at(ico, 4);
    let mut group = ico[..6].to_vec();
    for i in 0..count {
        let entry = &ico[6 + 16 * i as usize..][..16];
        let (size, offset) = (u32_at(entry, 8) as usize, u32_at(entry, 12) as usize);
        group.extend(&entry[..12]);
        group.extend((i + 1).to_le_bytes());
        let image = ico[offset..offset + size].to_vec();
        resources.entry(RT_ICON).or_default().insert(i as u32 + 1, image);
    }
    resources.entry(RT_GROUP_ICON).or_default().insert(1, group);
}

/// One node of a VS_VERSIONINFO tree.
fn version_node(key: &str, value: &[u8], value_len: u16, is_text: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let mut node = vec![0u8; 6];
    for unit in key.encode_utf16().chain([0]) {
        node.extend(unit.to_le_bytes());
    }
    let pad = |node: &mut Vec<u8>| {
        while node.len() % 4 != 0 {
            node.push(0);
        }
    };
    pad(&mut node);
    node.extend(value);
    for child in children {
        pad(&mut node);
        node.extend(child);
    }
    let len = node.len() as u16;
    node[0..2].copy_from_slice(&len.to_le_bytes());
    node[2..4].copy_from_slice(&value_len.to_le_bytes());
    node[4..6].copy_from_slice(&(is_text as u16).to_le_bytes());
    node
}

fn version_info() -> Vec<u8> {
    let part = |name: &str| env::var(name).unwrap().parse::<u32>().unwrap_or(0);
    let high = part("CARGO_PKG_VERSION_MAJOR") << 16 | part("CARGO_PKG_VERSION_MINOR");
    let low = part("CARGO_PKG_VERSION_PATCH") << 16;
    let version = env::var("CARGO_PKG_VERSION").unwrap();

    let mut fixed = Vec::new();
    for value in [0xFEEF04BDu32, 0x10000, high, low, high, low, 0x3F, 0, 0x40004, 1, 0, 0, 0] {
        fixed.extend(value.to_le_bytes());
    }

    let strings: Vec<Vec<u8>> = [
        ("CompanyName", "Ruststrap"),
        ("FileDescription", "Ruststrap"),
        ("FileVersion", &version),
        ("InternalName", "ruststrap"),
        ("LegalCopyright", "MIT License. Based on Corestrap (Bloxstrap)."),
        ("OriginalFilename", "Ruststrap.exe"),
        ("ProductName", "Ruststrap"),
        ("ProductVersion", &version),
    ]
    .iter()
    .map(|(key, value)| {
        let units: Vec<u16> = value.encode_utf16().chain([0]).collect();
        let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        version_node(key, &bytes, units.len() as u16, true, &[])
    })
    .collect();

    let table = version_node("040904B0", &[], 0, true, &strings);
    let string_info = version_node("StringFileInfo", &[], 0, true, &[table]);
    let translation = version_node("Translation", &[0x09, 0x04, 0xB0, 0x04], 4, false, &[]);
    let var_info = version_node("VarFileInfo", &[], 0, true, &[translation]);
    version_node("VS_VERSION_INFO", &fixed, fixed.len() as u16, false, &[string_info, var_info])
}

/// Lays out the three-level resource directory (type, id, language).
/// Returns the section data and the offsets that hold image-relative addresses.
fn resource_section(resources: &Resources) -> (Vec<u8>, Vec<u32>) {
    fn directory(out: &mut Vec<u8>, entries: &[(u32, u32)]) {
        out.extend([0u8; 12]);
        out.extend(0u16.to_le_bytes());
        out.extend((entries.len() as u16).to_le_bytes());
        for (id, offset) in entries {
            out.extend(id.to_le_bytes());
            out.extend(offset.to_le_bytes());
        }
    }
    const SUBDIRECTORY: u32 = 0x8000_0000;

    let types = resources.len();
    let leaves: usize = resources.values().map(|ids| ids.len()).sum();
    let ids_at = 16 + 8 * types;
    let langs_at = ids_at + 16 * types + 8 * leaves;
    let entries_at = langs_at + 24 * leaves;
    let data_at = entries_at + 16 * leaves;

    let mut out = Vec::new();

    let mut offset = ids_at;
    let mut list = Vec::new();
    for (kind, ids) in resources {
        list.push((*kind, offset as u32 | SUBDIRECTORY));
        offset += 16 + 8 * ids.len();
    }
    directory(&mut out, &list);

    let mut leaf = 0;
    for ids in resources.values() {
        let mut list = Vec::new();
        for id in ids.keys() {
            list.push((*id, (langs_at + 24 * leaf) as u32 | SUBDIRECTORY));
            leaf += 1;
        }
        directory(&mut out, &list);
    }

    for leaf in 0..leaves {
        directory(&mut out, &[(LANG_EN_US, (entries_at + 16 * leaf) as u32)]);
    }

    let mut relocations = Vec::new();
    let mut data = Vec::new();
    for bytes in resources.values().flat_map(|ids| ids.values()) {
        while data.len() % 8 != 0 {
            data.push(0);
        }
        relocations.push(out.len() as u32);
        out.extend(((data_at + data.len()) as u32).to_le_bytes());
        out.extend((bytes.len() as u32).to_le_bytes());
        out.extend([0u8; 8]);
        data.extend(bytes);
    }
    out.extend(data);
    (out, relocations)
}

fn coff_object(section: &[u8], relocations: &[u32]) -> Vec<u8> {
    let (machine, addr32nb) = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => (0xAA64u16, 2u16),
        _ => (0x8664, 3),
    };
    let data_at = 60u32;
    let relocations_at = data_at + section.len() as u32;
    let symbols_at = relocations_at + 10 * relocations.len() as u32;

    let mut out = Vec::new();
    out.extend(machine.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend(symbols_at.to_le_bytes());
    out.extend(1u32.to_le_bytes());
    out.extend(0u32.to_le_bytes());

    out.extend(b".rsrc\0\0\0");
    out.extend([0u8; 8]);
    out.extend((section.len() as u32).to_le_bytes());
    out.extend(data_at.to_le_bytes());
    out.extend(relocations_at.to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend((relocations.len() as u16).to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend(0x4030_0040u32.to_le_bytes()); // initialized data, readable, align 4

    out.extend(section);
    for offset in relocations {
        out.extend(offset.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend(addr32nb.to_le_bytes());
    }

    out.extend(b".rsrc\0\0\0");
    out.extend(0u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend([3, 0]);
    out.extend(4u32.to_le_bytes()); // empty string table
    out
}
