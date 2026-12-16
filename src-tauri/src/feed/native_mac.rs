//! macOS side of `native.rs`. Filled in below.

use super::super::{Res, fail};
use std::path::{Path, PathBuf};

pub fn ocr(_img: &image::DynamicImage) -> Res<String> {
    fail("Reading text in pictures is not available on this computer.")
}

pub fn render_pdf(_path: &Path, _dpi: f32, _limit: Option<u32>, _each: &mut dyn FnMut(u32, u32, image::DynamicImage) -> Res<()>) -> Res<u32> {
    fail("Drawing PDF pages is not available on this computer.")
}

pub fn finder_selection() -> Result<Vec<PathBuf>, String> {
    Ok(Vec::new())
}
