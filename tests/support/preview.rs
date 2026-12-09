pub(crate) fn save(name: &str, image: &image::RgbImage) {
    if std::env::var("RENDERER_TEST_PREVIEWS").as_deref() == Ok("1") {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/previews");
        std::fs::create_dir_all(&dir).unwrap();
        image.save(dir.join(name)).unwrap();
    }
}
