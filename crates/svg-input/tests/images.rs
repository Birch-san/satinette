//! `<image>` elements become raster guides (`Design::images`).

use base64::Engine;

fn png(w: u32, h: u32, rgb: &[u8]) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::write_buffer_with_format(&mut out, rgb, w, h, image::ExtendedColorType::Rgb8, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

#[test]
fn data_uri_image_is_placed_by_its_attributes() {
    // 2×1 pixels: red, blue
    let data = base64::engine::general_purpose::STANDARD.encode(png(2, 1, &[255, 0, 0, 0, 0, 255]));
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100" height="100" viewBox="0 0 100 100">
<g transform="translate(5,7)"><image id="paint" x="10" y="20" width="40" height="10" preserveAspectRatio="none" xlink:href="data:image/png;base64,{data}"/></g>
<rect x="0" y="0" width="10" height="10" style="fill:#000"/>
</svg>"##
    );
    let d = svg_input::load_svg(&svg, "t").unwrap();
    assert_eq!(d.objects.len(), 1, "the image is not stitched");
    assert_eq!(d.images.len(), 1);
    let img = &d.images[0];
    assert_eq!((img.width, img.height), (2, 1));
    assert_eq!(img.pixel(0, 0), Some([255, 0, 0]));
    assert_eq!(img.pixel(1, 0), Some([0, 0, 255]));
    // pixel space (0,0)-(2,1) onto x 15..55, y 27..37 (96 dpi user units = document px)
    let a = img.transform.apply(inkstitch_core::Point::new(0.0, 0.0));
    let b = img.transform.apply(inkstitch_core::Point::new(2.0, 1.0));
    assert!((a.x - 15.0).abs() < 1e-6 && (a.y - 27.0).abs() < 1e-6, "{a:?}");
    assert!((b.x - 55.0).abs() < 1e-6 && (b.y - 37.0).abs() < 1e-6, "{b:?}");
}
