// SPDX-License-Identifier: AGPL-3.0-or-later
// Resources of fast.exe: the icon and an application manifest that asks
// Windows not to open a console when fast.exe starts from Explorer
// (consoleAllocationPolicy, Windows 11 24H2 and later). Without it the
// program still works: it closes the console it got and hands over to
// fastw.exe, and the console only flashes.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ico = out.join("fast.ico");
    let file = fast_core::icon::ico_file(&[16, 20, 24, 32, 40, 48, 64, 256]);
    std::fs::write(&ico, file).expect("icon");
    let manifest = out.join("fast.manifest");
    std::fs::write(&manifest, MANIFEST).expect("manifest");
    let rc = out.join("fast-cli.rc");
    let slash = |p: &std::path::Path| p.display().to_string().replace('\\', "/");
    std::fs::write(
        &rc,
        format!(
            "1 ICON \"{}\"\n1 24 \"{}\"\n",
            slash(&ico),
            slash(&manifest)
        ),
    )
    .expect("rc");
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_required()
        .expect("fast.exe needs its manifest: a resource compiler (rc.exe or windres)");
}

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
      <consoleAllocationPolicy xmlns="http://schemas.microsoft.com/SMI/2024/WindowsSettings">detached</consoleAllocationPolicy>
    </windowsSettings>
  </application>
</assembly>
"#;
