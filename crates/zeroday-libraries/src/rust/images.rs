//! `hound` and `image`.

use zeroday_ast::{Library, READ_FILE, WRITE_FILE, does, makes};

pub fn library() -> Library {
    Library::rust("images")
        .calls(
            &["image"],
            &["image_dimensions", "open"],
            does(READ_FILE, 0),
        )
        .calls(
            &["image"],
            &["save_buffer", "save_buffer_with_format"],
            does(WRITE_FILE, 0),
        )
        .methods(
            &[
                "image::DynamicImage",
                "image::ImageBuffer",
                "image::RgbImage",
                "image::RgbaImage",
            ],
            &["save", "save_with_format"],
            does(WRITE_FILE, 1),
        )
        .calls(
            &[
                "hound::WavReader",
                "image::ImageReader",
                "image::io::Reader",
            ],
            &["open"],
            does(READ_FILE, 0).also_after_a_dot(),
        )
        .calls(
            &["hound::WavWriter"],
            &["append"],
            does(WRITE_FILE, 0).also_after_a_dot(),
        )
        .calls(&["hound::WavWriter"], &["create"], does(WRITE_FILE, 0))
        .calls(
            &["image"],
            &["load_from_memory", "load_from_memory_with_format", "open"],
            makes("image::DynamicImage"),
        )
}
