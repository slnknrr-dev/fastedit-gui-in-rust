// SPDX-License-Identifier: AGPL-3.0-or-later
// Resources: the application manifest (Common Controls 6, per-monitor DPI,
// UTF-8 code page, long paths) and the icon. The manifest needs no resource
// compiler; the icon is compiled when rc.exe or windres is available.
// Other editions' binaries use the same script.
use embed_manifest::manifest::{ActiveCodePage, DpiAwareness, Setting};
use embed_manifest::{embed_manifest, new_manifest};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let manifest = new_manifest("fast")
        .dpi_awareness(DpiAwareness::PerMonitorV2)
        .active_code_page(ActiveCodePage::Utf8)
        .long_path_aware(Setting::Enabled);
    embed_manifest(manifest).expect("cannot embed the manifest");

    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ico = out.join("fast.ico");
    let file = fast_core::icon::ico_file(&[16, 20, 24, 32, 40, 48, 64, 256]);
    std::fs::write(&ico, file).expect("icon");
    let rc = out.join("fast.rc");
    let path = ico.display().to_string().replace('\\', "/");
    std::fs::write(&rc, format!("1 ICON \"{path}\"\n")).expect("rc");
    if let Err(e) = embed_resource::compile(&rc, embed_resource::NONE).manifest_optional() {
        println!("cargo:warning=icon resource not embedded: {e:?}");
    }
}
