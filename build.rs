//! Embeds the app icon and version information in whatsapp.exe.
//!
//! The icon is drawn by `src/icon.rs`. MSVC builds receive a hand-packed `.res`;
//! GNU/MinGW builds receive a COFF resource object produced by `windres`, so
//! cross-built executables and shortcuts do not end up with a blank icon.

#[allow(dead_code)]
#[path = "src/icon.rs"]
mod icon;

const SIZES: [usize; 9] = [16, 20, 24, 32, 40, 48, 64, 128, 256];

fn pngs() -> Vec<(usize, Vec<u8>)> {
    SIZES
        .iter()
        .map(|&size| (size, icon::png(&icon::rgba(size).0, size as u32, size as u32)))
        .collect()
}

/// A standard multi-size `.ico` whose images are PNG-compressed.
fn ico() -> Vec<u8> {
    let images = pngs();
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // icon
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + images.len() * 16;
    for (size, png) in &images {
        let dim = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += png.len();
    }
    for (_, png) in images {
        out.extend_from_slice(&png);
    }
    out
}

fn entry(out: &mut Vec<u8>, kind: u16, id: u16, flags: u16, data: &[u8]) {
    let w32 = |o: &mut Vec<u8>, v: u32| o.extend_from_slice(&v.to_le_bytes());
    let w16 = |o: &mut Vec<u8>, v: u16| o.extend_from_slice(&v.to_le_bytes());
    w32(out, data.len() as u32); // DataSize
    w32(out, 32); // HeaderSize
    w16(out, 0xffff);
    w16(out, kind); // TYPE
    w16(out, 0xffff);
    w16(out, id); // NAME
    w32(out, 0); // DataVersion
    w16(out, flags); // MemoryFlags
    w16(out, 0x0409); // LanguageId
    w32(out, 0); // Version
    w32(out, 0); // Characteristics
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
}

fn rc_script() -> String {
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.2.8-dual.13".into());
    let quad = version.rsplit('.').next().unwrap_or("2");
    format!(r#"
1 ICON "whatsapp-dual.ico"

1 VERSIONINFO
FILEVERSION 0,2,8,{quad}
PRODUCTVERSION 0,2,8,{quad}
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "Whatsapp-rs fork"
            VALUE "FileDescription", "WhatsApp Dual Account"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "whatsapp"
            VALUE "LegalCopyright", "MIT License"
            VALUE "OriginalFilename", "whatsapp.exe"
            VALUE "ProductName", "WhatsApp Dual Account"
            VALUE "ProductVersion", "{version}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#)
}

fn embed_msvc(out_dir: &std::path::Path) {
    // Prefer a real resource compiler so VERSIONINFO is embedded too.
    // Fall back to the hand-packed icon-only .res when none is available
    // (plain Windows build.ps1 without rc.exe/llvm-rc on PATH).
    let ico_path = out_dir.join("whatsapp-dual.ico");
    // Keep a copy where packaging scripts can find it without hunting OUT_DIR
    // (the .ico is generated, not committed, so CI needs this for NSIS).
    if let Ok(manifest) = std::env::var("CARGO_MANIFEST_DIR") {
        let assets = std::path::Path::new(&manifest).join("packaging/windows");
        if std::fs::create_dir_all(&assets).is_ok() {
            let _ = std::fs::write(assets.join("whatsapp-dual.ico"), ico());
        }
    }
    if std::fs::write(&ico_path, ico()).is_ok() {
        let rc_path = out_dir.join("whatsapp-dual.rc");
        let res_path = out_dir.join("whatsapp-dual.res");
        if std::fs::write(&rc_path, rc_script()).is_ok() {
            let candidates: Vec<String> = std::env::var("RC").map(|v| vec![v]).unwrap_or_else(|_| vec!["llvm-rc".into(), "llvm-rc-23".into(), "rc.exe".into(), "rc".into()]);
            for rc in candidates {
                let ok = std::process::Command::new(&rc).arg(format!("/fo{}", res_path.display())).arg(&rc_path).status().map(|st| st.success()).unwrap_or(false);
                if ok && res_path.exists() {
                    println!("cargo:rustc-link-arg-bins={}", res_path.display());
                    return;
                }
            }
        }
    }

    const RT_ICON: u16 = 3;
    const RT_GROUP_ICON: u16 = 14;
    let mut res = vec![];
    entry(&mut res, 0, 0, 0, &[]); // the empty first entry every .res file starts with
    let mut group = vec![0u8, 0, 1, 0];
    group.extend_from_slice(&(SIZES.len() as u16).to_le_bytes());
    for (i, (size, png)) in pngs().into_iter().enumerate() {
        let id = i as u16 + 1;
        entry(&mut res, RT_ICON, id, 0x1010, &png);
        let dim = if size >= 256 { 0 } else { size as u8 };
        group.extend_from_slice(&[dim, dim, 0, 0]);
        group.extend_from_slice(&1u16.to_le_bytes()); // planes
        group.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        group.extend_from_slice(&(png.len() as u32).to_le_bytes());
        group.extend_from_slice(&id.to_le_bytes());
    }
    entry(&mut res, RT_GROUP_ICON, 1, 0x1030, &group);
    let path = out_dir.join("icon.res");
    std::fs::write(&path, res).unwrap();
    println!("cargo:rustc-link-arg-bins={}", path.display());
}

fn embed_gnu(out_dir: &std::path::Path) {
    let ico_path = out_dir.join("whatsapp-dual.ico");
    std::fs::write(&ico_path, ico()).unwrap();

    // Keep a copy where packaging scripts can find it without hunting OUT_DIR.
    if let Ok(manifest) = std::env::var("CARGO_MANIFEST_DIR") {
        let assets = std::path::Path::new(&manifest).join("packaging/windows");
        if std::fs::create_dir_all(&assets).is_ok() {
            let _ = std::fs::write(assets.join("whatsapp-dual.ico"), ico());
        }
    }

    let rc_path = out_dir.join("whatsapp-dual.rc");
    let rc = rc_script();

    std::fs::write(&rc_path, rc).unwrap();

    let object = out_dir.join("whatsapp-dual-resources.o");
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| {
        match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
            Ok("x86_64") => "x86_64-w64-mingw32-windres".to_string(),
            Ok("x86") => "i686-w64-mingw32-windres".to_string(),
            Ok("aarch64") => "aarch64-w64-mingw32-windres".to_string(),
            _ => "windres".to_string(),
        }
    });
    let status = std::process::Command::new(&windres)
        .arg("--input-format=rc")
        .arg("--output-format=coff")
        .arg(&rc_path)
        .arg(&object)
        .status()
        .unwrap_or_else(|e| panic!("failed to run {windres}: {e}"));
    assert!(status.success(), "{windres} failed with {status}");
    println!("cargo:rustc-link-arg-bins={}", object.display());
}

fn main() {
    println!("cargo:rerun-if-changed=src/icon.rs");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=WINDRES");
    println!("cargo:rerun-if-env-changed=RC");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        embed_gnu(&out_dir);
    } else {
        embed_msvc(&out_dir);
    }
}
