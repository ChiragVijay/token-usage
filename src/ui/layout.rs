//! Page sizing shared by the Activity and Settings pages.

pub fn page_padding(width: f32, height: f32) -> f32 {
    if width < 1000. || height < 700. {
        16.
    } else {
        32.
    }
}

/// Width available to page content inside the padding.
pub fn content_width(width: f32, height: f32) -> f32 {
    width - page_padding(width, height) * 2.
}
