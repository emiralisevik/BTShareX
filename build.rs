// Build script: generates the BTShareX application icon (.ico) procedurally so the
// repository needs no binary assets, then embeds it plus a DPI-aware manifest into the
// executable using rc.exe when it is available (MSVC toolchain). If rc.exe is missing the
// build still succeeds; the runtime icon (tray + window) is generated in code anyway.

use std::{env, fs, path::PathBuf, process::Command};

#[allow(dead_code)]
#[path = "src/icon.rs"]
mod icon;

fn icon_rgba(size: u32) -> Vec<u8> {
    icon::emblem_rgba(size, false)
}

fn png_bytes(size: u32) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, size, size);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&icon_rgba(size)).unwrap();
    }
    out
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icon.rs");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let sizes = [16u32, 24, 32, 48, 64, 128, 256];
    let images: Vec<Vec<u8>> = sizes.iter().map(|&s| png_bytes(s)).collect();
    let mut ico = Vec::new();
    ico.extend_from_slice(&[0, 0, 1, 0]);
    ico.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (i, &s) in sizes.iter().enumerate() {
        let b = if s >= 256 { 0 } else { s as u8 };
        ico.extend_from_slice(&[b, b, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&32u16.to_le_bytes());
        ico.extend_from_slice(&(images[i].len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += images[i].len() as u32;
    }
    for img in &images {
        ico.extend_from_slice(img);
    }
    let ico_path = out.join("btsharex.ico");
    fs::write(&ico_path, &ico).unwrap();

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Delay-load DLLs that are not needed to show the first window (or for a warm start
    // that just forwards arguments to the running instance). Cuts process start time.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for dll in [
            "d3d11.dll", "dxgi.dll", "winmm.dll", "dwmapi.dll", "ws2_32.dll", "shell32.dll",
            "shlwapi.dll", "comctl32.dll", "oleaut32.dll", "ole32.dll", "imm32.dll", "uxtheme.dll",
            "bcrypt.dll", "mfplat.dll", "mfreadwrite.dll", "opengl32.dll", "d3dcompiler_47.dll",
        ] {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}");
        }
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
    let manifest = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="1.0.0.0" processorArchitecture="*" name="BTShareX" type="win32"/>
  <dependency><dependentAssembly><assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
    <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
  </windowsSettings></application>
</assembly>"#;
    let man_path = out.join("btsharex.manifest");
    fs::write(&man_path, manifest).unwrap();
    let rc_path = out.join("btsharex.rc");
    let esc = |p: &PathBuf| p.display().to_string().replace('\\', "\\\\");
    fs::write(&rc_path, format!("1 ICON \"{}\"\n1 24 \"{}\"\n", esc(&ico_path), esc(&man_path))).unwrap();
    let res_path = out.join("btsharex.res");
    if let Some(rc) = find_rc() {
        let ok = Command::new(&rc).arg("/nologo").arg("/fo").arg(&res_path).arg(&rc_path).status().map(|s| s.success()).unwrap_or(false);
        if ok {
            println!("cargo:rustc-link-arg-bins={}", res_path.display());
        } else {
            println!("cargo:warning=rc.exe failed; executable will have no embedded icon");
        }
    } else {
        println!("cargo:warning=rc.exe not found; executable will have no embedded icon");
    }
}

fn find_rc() -> Option<PathBuf> {
    if let Ok(p) = env::var("RC") {
        return Some(PathBuf::from(p));
    }
    let roots = [r"C:\Program Files (x86)\Windows Kits\10\bin", r"C:\Program Files\Windows Kits\10\bin"];
    for root in roots {
        let Ok(rd) = fs::read_dir(root) else { continue };
        let mut vers: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.join("x64").join("rc.exe").exists()).collect();
        vers.sort();
        if let Some(v) = vers.pop() {
            return Some(v.join("x64").join("rc.exe"));
        }
    }
    None
}
