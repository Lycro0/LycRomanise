fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    embed_resource::compile("assets/app.rc", embed_resource::NONE).manifest_optional().unwrap();
    slint_build::compile("ui/settings.slint").unwrap();
}
