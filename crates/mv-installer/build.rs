use flate2::{write::ZlibEncoder, Compression};
use std::{
    env,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

fn collect_files_recursive(root: &Path, current: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(current) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_files_recursive(root, &p, out);
        } else if let Ok(rel) = p.strip_prefix(root) {
            let web_path = format!("/{}", rel.to_string_lossy().replace('\\', "/"));
            out.push((web_path, p));
        }
    }
}

fn guess_mime(web_path: &str) -> &'static str {
    if web_path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if web_path.ends_with(".js") || web_path.ends_with(".mjs") {
        "application/javascript; charset=utf-8"
    } else if web_path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if web_path.ends_with(".svg") {
        "image/svg+xml"
    } else if web_path.ends_with(".png") {
        "image/png"
    } else if web_path.ends_with(".ico") {
        "image/x-icon"
    } else if web_path.ends_with(".woff2") {
        "font/woff2"
    } else if web_path.ends_with(".woff") {
        "font/woff"
    } else if web_path.ends_with(".json") {
        "application/json; charset=utf-8"
    } else {
        "application/octet-stream"
    }
}

fn compress_file_or_placeholder(src: Option<&Path>, dest: &Path, require_real: bool) -> (bool, String) {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
    let (has_real, raw_bytes) = if let Some(p) = src {
        if !p.is_file() {
            if require_real {
                panic!(
                    "MV_EMBED_PAYLOADS=1 yêu cầu tệp nhị phân thực tế tại {} nhưng không tìm thấy!",
                    p.display()
                );
            }
            (false, b"MV_PLACEHOLDER_BINARY".to_vec())
        } else {
            match fs::read(p) {
                Ok(bytes) if !bytes.is_empty() => (true, bytes),
                Ok(_) if require_real => {
                    panic!(
                        "MV_EMBED_PAYLOADS=1: tệp nhị phân {} bị rỗng (0 byte)!",
                        p.display()
                    );
                }
                Err(e) if require_real => {
                    panic!(
                        "MV_EMBED_PAYLOADS=1: không thể đọc tệp nhị phân {}: {e}",
                        p.display()
                    );
                }
                _ => (false, b"MV_PLACEHOLDER_BINARY".to_vec()),
            }
        }
    } else {
        (false, b"MV_PLACEHOLDER_BINARY".to_vec())
    };
    let digest = blake3::hash(&raw_bytes).to_hex().to_string();
    encoder.write_all(&raw_bytes).expect("compress payload");
    let compressed = encoder.finish().expect("finish zlib compression");
    fs::write(dest, compressed).expect("write compressed payload");
    (has_real, digest)
}

fn generate_ui_assets_rs(manifest_dir: &Path, out_dir: &Path) {
    let dist_dir = manifest_dir.join("..").join("..").join("dist-installer");
    println!("cargo:rerun-if-changed={}", dist_dir.display());

    let mut files = Vec::new();
    if dist_dir.is_dir() {
        collect_files_recursive(&dist_dir, &dist_dir, &mut files);
    }

    let mut code = String::new();
    code.push_str("pub fn get_ui_asset(path: &str) -> Option<(&'static str, &'static [u8])> {\n");
    code.push_str("    let normalized = match path {\n");
    code.push_str("        \"\" | \"/\" | \"/index.html\" => \"/installer.html\",\n");
    code.push_str("        other => other,\n");
    code.push_str("    };\n");
    code.push_str("    match normalized {\n");

    if files.is_empty() {
        code.push_str(
            "        \"/installer.html\" => Some((\"text/html; charset=utf-8\", b\"<!doctype html><html><body>MinViewer Installer UI Placeholder</body></html>\")),\n",
        );
    } else {
        for (web_path, disk_path) in &files {
            println!("cargo:rerun-if-changed={}", disk_path.display());
            let mime = guess_mime(web_path);
            let abs = fs::canonicalize(disk_path)
                .unwrap_or_else(|_| disk_path.clone())
                .to_string_lossy()
                .replace('\\', "/");
            // Strip Windows UNC prefix `//?/` for include_bytes! compatibility
            let clean_abs = abs.strip_prefix("//?/").unwrap_or(&abs);
            code.push_str(&format!(
                "        {:?} => Some(({:?}, include_bytes!({:?}))),\n",
                web_path, mime, clean_abs
            ));
        }
    }

    code.push_str("        _ => None,\n");
    code.push_str("    }\n");
    code.push_str("}\n");

    fs::write(out_dir.join("ui_assets.rs"), code).expect("write ui_assets.rs");
}

fn parse_semver_tuple(ver: &str) -> (u16, u16, u16) {
    let clean = ver.split('-').next().unwrap_or(ver);
    let mut parts = clean.split('.').filter_map(|p| p.parse::<u16>().ok());
    let major = parts.next().unwrap_or(0);
    let minor = parts.next().unwrap_or(1);
    let patch = parts.next().unwrap_or(0);
    (major, minor, patch)
}

fn build_versioninfo_rc_block(
    pkg_version: &str,
    file_description: &str,
    internal_name: &str,
    original_filename: &str,
) -> String {
    let (major, minor, patch) = parse_semver_tuple(pkg_version);
    let file_ver_str = format!("{major}.{minor}.{patch}.0");
    format!(
        r#"1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "MinViewer P2P\0"
            VALUE "FileDescription", "{file_description}\0"
            VALUE "FileVersion", "{file_ver_str}\0"
            VALUE "InternalName", "{internal_name}\0"
            VALUE "LegalCopyright", "Copyright (c) 2026 MinViewer Contributors (MIT License)\0"
            VALUE "OriginalFilename", "{original_filename}\0"
            VALUE "ProductName", "MinViewer\0"
            VALUE "ProductVersion", "{pkg_version}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    )
}

fn embed_windows_resources(manifest_dir: &Path, out_dir: &Path) {
    let pkg_version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".to_string());
    let manifest_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*" />
    </dependentAssembly>
  </dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false" />
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}" />
      <supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}" />
      <supportedOS Id="{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}" />
      <supportedOS Id="{35138b9a-5d96-4fbd-8e2d-a2440225f93a}" />
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
</assembly>"#;

    let manifest_path = out_dir.join("installer.manifest");
    fs::write(&manifest_path, manifest_xml).expect("write manifest");

    let assets_dir = manifest_dir.join("assets");
    let setup_ico = assets_dir.join("setup-icon.ico");
    let uninstall_ico = assets_dir.join("uninstall-icon.ico");
    println!("cargo:rerun-if-changed={}", setup_ico.display());
    println!("cargo:rerun-if-changed={}", uninstall_ico.display());

    let manifest_escaped = manifest_path.to_string_lossy().replace('\\', "/");

    {
        let icon_line = if setup_ico.is_file() {
            let setup_ico_escaped = setup_ico.to_string_lossy().replace('\\', "/");
            format!("1 ICON \"{setup_ico_escaped}\"\n")
        } else {
            String::new()
        };
        let setup_ver_rc = build_versioninfo_rc_block(
            &pkg_version,
            "MinViewer Setup Installer",
            "mv-setup",
            "mv-setup.exe",
        );
        let setup_rc = out_dir.join("mv_setup.rc");
        let rc_body = format!(
            "#pragma code_page(65001)\n{icon_line}1 24 \"{manifest_escaped}\"\n\n{setup_ver_rc}"
        );
        let mut f = File::create(&setup_rc).expect("create mv_setup.rc");
        f.write_all(rc_body.as_bytes()).expect("write mv_setup.rc");
        embed_resource::compile_for(&setup_rc, ["mv-setup"], &[] as &[&str])
            .manifest_optional()
            .unwrap();
    }

    {
        let icon_line = if uninstall_ico.is_file() {
            let uninst_ico_escaped = uninstall_ico.to_string_lossy().replace('\\', "/");
            format!("1 ICON \"{uninst_ico_escaped}\"\n")
        } else {
            String::new()
        };
        let uninst_ver_rc = build_versioninfo_rc_block(
            &pkg_version,
            "MinViewer Maintenance & Uninstaller",
            "mv-uninstall",
            "mv-uninstall.exe",
        );
        let uninst_rc = out_dir.join("mv_uninstall.rc");
        let rc_body = format!(
            "#pragma code_page(65001)\n{icon_line}1 24 \"{manifest_escaped}\"\n\n{uninst_ver_rc}"
        );
        let mut f = File::create(&uninst_rc).expect("create mv_uninstall.rc");
        f.write_all(rc_body.as_bytes())
            .expect("write mv_uninstall.rc");
        embed_resource::compile_for(&uninst_rc, ["mv-uninstall"], &[] as &[&str])
            .manifest_optional()
            .unwrap();
    }
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    println!("cargo:rerun-if-env-changed=MV_EMBED_PAYLOADS");
    println!("cargo:rerun-if-env-changed=MV_MAIN_EXE_PATH");
    println!("cargo:rerun-if-env-changed=MV_UNINSTALL_EXE_PATH");

    generate_ui_assets_rs(&manifest_dir, &out_dir);

    let embed_real = env::var("MV_EMBED_PAYLOADS").unwrap_or_default() == "1";
    let default_main = manifest_dir
        .join("..")
        .join("..")
        .join("target")
        .join("release")
        .join("minviewer.exe");
    let default_uninst = manifest_dir
        .join("..")
        .join("..")
        .join("target")
        .join("release")
        .join("mv-uninstall.exe");

    let main_path = env::var("MV_MAIN_EXE_PATH")
        .map(PathBuf::from)
        .unwrap_or(default_main);
    let uninst_path = env::var("MV_UNINSTALL_EXE_PATH")
        .map(PathBuf::from)
        .unwrap_or(default_uninst);

    if embed_real {
        println!("cargo:rerun-if-changed={}", main_path.display());
        println!("cargo:rerun-if-changed={}", uninst_path.display());
    }

    let main_zz = out_dir.join("minviewer.exe.zz");
    let uninst_zz = out_dir.join("mv-uninstall.exe.zz");

    let (has_main, main_blake3) = compress_file_or_placeholder(
        if embed_real {
            Some(main_path.as_path())
        } else {
            None
        },
        &main_zz,
        embed_real,
    );
    let (has_uninst, uninst_blake3) = compress_file_or_placeholder(
        if embed_real {
            Some(uninst_path.as_path())
        } else {
            None
        },
        &uninst_zz,
        embed_real,
    );

    let meta_rs = format!(
        "pub const HAS_EMBEDDED_RELEASE_PAYLOADS: bool = {};\npub const EMBEDDED_MAIN_EXE_BLAKE3: &str = {:?};\npub const EMBEDDED_UNINSTALL_EXE_BLAKE3: &str = {:?};\n",
        has_main && has_uninst,
        main_blake3,
        uninst_blake3
    );
    fs::write(out_dir.join("payload_meta.rs"), meta_rs).expect("write payload_meta.rs");

    if env::var("CARGO_CFG_TARGET_OS").unwrap_or_default() == "windows" {
        embed_windows_resources(&manifest_dir, &out_dir);
    }
}
