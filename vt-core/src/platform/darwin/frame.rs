//! The transfer surface of a frame on macOS: the global IOSurface that the last draw drew into, which the image envelope
//! names by its identifier and nonce (core docs/spec/sidecars.md#image-envelope).

use crate::frame::{CFrame, Frame};

unsafe extern "C" {
    fn frame_id(frame: *mut CFrame) -> u32;
    fn frame_nonce(frame: *mut CFrame, buf: *mut u8);
}

impl Frame {
    pub fn id(&self) -> u32 {
        unsafe { frame_id(self.ptr) }
    }

    pub fn nonce(&self) -> [u8; 16] {
        let mut buf = [0u8; 16];
        unsafe {
            frame_nonce(self.ptr, buf.as_mut_ptr());
        }
        buf
    }
}

/// The token of the image envelope of the frame: the global identifier and the nonce of its IOSurface, which the host looks
/// up. No descriptor travels with the envelope on macOS.
pub(crate) fn image_token(frame: &Frame) -> Result<crate::frame::ImageToken, String> {
    use base64::Engine as _;
    Ok(crate::frame::ImageToken {
        token: serde_json::json!({
            "kind": "iosurface-global",
            "id": frame.id(),
            "nonce": base64::engine::general_purpose::STANDARD.encode(frame.nonce()),
        }),
        descriptor: None,
    })
}
