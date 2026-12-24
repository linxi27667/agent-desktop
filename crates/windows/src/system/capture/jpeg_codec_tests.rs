use super::*;

#[test]
fn jpeg_roundtrip_encodes_valid_header_and_decodes_dimensions() {
    crate::tree::fixture::bootstrap();
    let pixels = vec![120u8; 8 * 6 * 4];
    let deadline = Deadline::after(5_000).expect("deadline");
    let jpeg = encode_bgra_to_jpeg(&pixels, 8, 6, 32, deadline).expect("encode jpeg");
    assert!(jpeg.starts_with(&[0xFF, 0xD8]));
    let (decoded, width, height) = decode_image_to_bgra(&jpeg, deadline).expect("decode jpeg");
    assert_eq!((width, height), (8, 6));
    assert_eq!(decoded.len(), 8 * 6 * 4);
}

#[test]
fn decode_image_rejects_empty_payload() {
    let deadline = Deadline::after(5_000).expect("deadline");
    let error = decode_image_to_bgra(&[], deadline).expect_err("empty payload fails");
    assert_eq!(error.code, ErrorCode::InvalidArgs);
}
