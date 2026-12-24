//! What the media tests share.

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
