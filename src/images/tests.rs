use base64::{Engine as _, engine::general_purpose::STANDARD};
use roomkit_tui::protocol::ImageUpload;

pub(crate) fn fixture() -> crate::Result<ImageUpload> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&[255, 0, 0, 255])?;
        writer.finish()?;
    }
    Ok(ImageUpload::png(
        "fixture.png",
        STANDARD.encode(bytes),
        1,
        1,
    ))
}
