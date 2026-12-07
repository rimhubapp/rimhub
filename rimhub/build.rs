//! Gives the Windows program RimHub's icon (`assets/rimhub.ico`, made by `tools/icons.py`), so
//! Explorer, shortcuts and the taskbar show it before the window opens. Elsewhere it does nothing.

fn main() {
    println!("cargo::rerun-if-changed=assets/rimhub.rc");
    println!("cargo::rerun-if-changed=assets/rimhub.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/rimhub.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("the icon is compiled into the Windows program");
    }
}
