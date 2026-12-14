use std::{
    env,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

fn parse_semver_tuple(ver: &str) -> (u16, u16, u16) {
    let clean = ver.split('-').next().unwrap_or(ver);
    let mut parts = clean.split('.').filter_map(|p| p.parse::<u16>().ok());
    let major = parts.next().unwrap_or(0);
    let minor = parts.next().unwrap_or(5);
    let patch = parts.next().unwrap_or(0);
    (major, minor, patch)
}

fn build_versioninfo_rc_block(pkg_version: &str) -> String {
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
            VALUE "FileDescription", "MinViewer — Native P2P Remote Desktop\0"
            VALUE "FileVersion", "{file_ver_str}\0"
            VALUE "InternalName", "minviewer\0"
            VALUE "LegalCopyright", "Copyright (c) 2026 MinViewer Contributors (MIT License)\0"
            VALUE "OriginalFilename", "minviewer.exe\0"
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
    let pkg_version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.5.0".to_string());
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
    </windowsSettings>
  </application>
</assembly>"#;

    let manifest_path = out_dir.join("minviewer.manifest");
    fs::write(&manifest_path, manifest_xml).expect("write minviewer.manifest");

    let ico_path = manifest_dir
        .join("..")
        .join("..")
        .join("assets")
        .join("icons")
        .join("icon.ico");
    println!("cargo:rerun-if-changed={}", ico_path.display());

    let manifest_escaped = manifest_path.to_string_lossy().replace('\\', "/");
    let ver_rc = build_versioninfo_rc_block(&pkg_version);
    let icon_line = if ico_path.is_file() {
        let escaped = ico_path.to_string_lossy().replace('\\', "/");
        format!("1 ICON \"{escaped}\"\n")
    } else {
        String::new()
    };

    let rc_path = out_dir.join("minviewer.rc");
    let rc_body = format!(
        "#pragma code_page(65001)\n{icon_line}1 24 \"{manifest_escaped}\"\n\n{ver_rc}"
    );
    let mut f = File::create(&rc_path).expect("create minviewer.rc");
    f.write_all(rc_body.as_bytes()).expect("write minviewer.rc");

    embed_resource::compile(&rc_path, &[] as &[&str])
        .manifest_optional()
        .unwrap();
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    slint_build::compile("ui/app.slint").expect("compile Slint UI (ui/app.slint)");

    if env::var("CARGO_CFG_TARGET_OS").unwrap_or_default() == "windows" {
        embed_windows_resources(&manifest_dir, &out_dir);
    }
}
