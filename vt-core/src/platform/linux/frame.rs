//! The transfer image of a frame on Linux: the sealed memfd that the frame draws into, which travels as `SCM_RIGHTS`
//! ancillary data with the line of its image envelope (core docs/spec/native-surfaces.md#image-frames-on-linux).

use crate::frame::{CFrame, Frame};
use std::os::fd::{BorrowedFd, OwnedFd};

unsafe extern "C" {
    fn frame_descriptor(frame: *mut CFrame) -> i32;
}

impl Frame {
    /// The sealed memfd of the frame, which the frame owns while it exists.
    pub fn descriptor(&self) -> BorrowedFd<'_> {
        // SAFETY: the native frame owns the descriptor and closes it only in frame_drop, after the borrow of self ended.
        unsafe { BorrowedFd::borrow_raw(frame_descriptor(self.ptr)) }
    }
}

/// The token of the image envelope of the frame, `{"kind":"memfd"}`, and a duplicate of its memfd, which the transport
/// sends with the line of the envelope and closes after the send.
pub(crate) fn image_token(frame: &Frame) -> Result<crate::frame::ImageToken, String> {
    let descriptor: OwnedFd = frame
        .descriptor()
        .try_clone_to_owned()
        .map_err(|error| format!("duplicate the memfd of the frame: {error}"))?;
    Ok(crate::frame::ImageToken {
        token: serde_json::json!({"kind": "memfd"}),
        descriptor: Some(descriptor),
    })
}
