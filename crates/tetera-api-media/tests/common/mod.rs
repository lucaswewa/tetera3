//! What the media tests share: each test file uses some of it.

#![allow(dead_code)]

/// A JPEG's width and height, as its frame header (SOF0 to SOF2) gives them. Ported from
/// `tetera-server`'s preview test.
pub fn jpeg_size(jpeg: &[u8]) -> (u32, u32) {
    assert_eq!(
        jpeg[..2],
        [0xFF, 0xD8],
        "a JPEG begins with its start of image"
    );
    let mut at = 2;
    while at + 9 <= jpeg.len() {
        assert_eq!(jpeg[at], 0xFF, "a marker at {at}");
        let length = u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]);
        if (0xC0..=0xC2).contains(&jpeg[at + 1]) {
            let height = u16::from_be_bytes([jpeg[at + 5], jpeg[at + 6]]);
            let width = u16::from_be_bytes([jpeg[at + 7], jpeg[at + 8]]);
            return (u32::from(width), u32::from(height));
        }
        at += 2 + usize::from(length);
    }
    panic!("the JPEG has no frame header");
}

/// The least and the greatest sample of `jpeg`, decoded: far apart for a camera's pattern,
/// together for an image of one value.
pub fn range(jpeg: &[u8]) -> (u8, u8) {
    let decoded = tetera_jpeg::decode(jpeg, 64 << 20).expect("a JPEG libjpeg-turbo reads");
    let samples = decoded.samples();
    let low = samples.iter().copied().min().expect("a sample");
    let high = samples.iter().copied().max().expect("a sample");
    (low, high)
}
