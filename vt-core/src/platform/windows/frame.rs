//! The transfer image of a frame on Windows: the section backed by the paging file that the frame draws into, whose
//! handle value the token of its image envelope names, and which the host duplicates from this process (core
//! docs/spec/native-surfaces.md#image-frames-on-windows).

use crate::frame::{CFrame, Frame};

unsafe extern "C" {
    fn frame_section(frame: *mut CFrame) -> *mut std::ffi::c_void;
}

impl Frame {
    /// The value of the handle of the section of the frame in this process. The frame owns the handle and closes it only
    /// when the frame is dropped, so the handle stays open while a transfer of the frame waits for its answer.
    pub fn section_handle(&self) -> usize {
        // SAFETY: the native frame exists while self exists, and the call only reads its handle.
        unsafe { frame_section(self.ptr) as usize }
    }
}

/// The token of the image envelope of the frame, `{"kind":"section","handle":<value>}`. No descriptor travels with the
/// line: the host pulls the handle from the process of its connection with `DuplicateHandle`.
pub(crate) fn image_token(frame: &Frame) -> Result<crate::frame::ImageToken, String> {
    let handle = frame.section_handle();
    if handle == 0 {
        return Err("the frame has no section".to_string());
    }
    Ok(crate::frame::ImageToken {
        token: serde_json::json!({"kind": "section", "handle": handle}),
        descriptor: None,
    })
}

#[cfg(test)]
mod tests {
    use super::image_token;
    use crate::frame::{CursorRender, Frame, metrics};
    use crate::protocol::{Cell, Cursor, CursorShape, Rgb, Screen};
    use windows::Win32::Foundation::{
        CloseHandle, DUPLICATE_HANDLE_OPTIONS, DuplicateHandle, HANDLE,
    };
    use windows::Win32::System::Memory::{FILE_MAP_READ, MapViewOfFile, UnmapViewOfFile};
    use windows::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
    use windows::Win32::System::Threading::GetCurrentProcess;

    /// The access with which the host duplicates the handle of a section (core
    /// docs/spec/native-surfaces.md#image-frames-on-windows): `SECTION_QUERY | SECTION_MAP_READ`.
    const HOST_ACCESS: u32 = 0x0001 | 0x0004;

    /// A duplicate of the handle of the section with the access of the host, as the host takes it for an envelope.
    fn host_duplicate(frame: &Frame) -> HANDLE {
        let mut duplicate = HANDLE::default();
        // SAFETY: both process handles are the pseudo handle of this process, the source handle is the open section of
        // the frame, and the duplicate is stored in a local handle that the test closes.
        unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                HANDLE(frame.section_handle() as *mut std::ffi::c_void),
                GetCurrentProcess(),
                &mut duplicate,
                HOST_ACCESS,
                false,
                DUPLICATE_HANDLE_OPTIONS(0),
            )
        }
        .expect("duplicate the section with the access of the host");
        duplicate
    }

    /// The bytes of a read-only view of `length` bytes of the section, or None when the view cannot be mapped.
    fn view_bytes(section: HANDLE, length: usize) -> Option<Vec<u8>> {
        // SAFETY: the section is open; a view that maps returns its address, which is read for length bytes and unmapped.
        let view = unsafe { MapViewOfFile(section, FILE_MAP_READ, 0, 0, length) };
        if view.Value.is_null() {
            return None;
        }
        let bytes = unsafe { std::slice::from_raw_parts(view.Value as *const u8, length) }.to_vec();
        unsafe { UnmapViewOfFile(view) }.expect("unmap the view of the section");
        Some(bytes)
    }

    fn screen(cols: u16, rows: u16) -> Screen {
        Screen {
            cols,
            rows,
            cursor: Cursor {
                col: 0,
                row: 0,
                shape: CursorShape::Block,
                visible: false,
                blinking: false,
                blink_visible: true,
                focused: false,
                preedit: None,
            },
            scrollback: Default::default(),
            alternate: Default::default(),
            background: "#1e1e1e".to_string(),
            lines: (0..rows)
                .map(|_| (0..cols).map(|_| Cell::default()).collect())
                .collect(),
        }
    }

    /// The size of a page, to which the system rounds the size of a section of the paging file up.
    fn page_size() -> usize {
        let mut system = SYSTEM_INFO::default();
        // SAFETY: system lives during the call, which writes it.
        unsafe { GetSystemInfo(&mut system) };
        system.dwPageSize as usize
    }

    // The section holds width x 4 x height bytes rounded up to the page size, the MaximumSize that the host checks (core
    // docs/spec/native-surfaces.md#image-frames-on-windows): a view of the whole rounded size maps and a larger one does
    // not. The size of the frame is not a multiple of the page size, so the rounding shows.
    #[test]
    fn the_section_of_a_frame_holds_width_times_four_times_height_bytes_rounded_up_to_the_page() {
        let (width, height) = (37u32, 11u32);
        let size = (width * 4 * height) as usize;
        let page = page_size();
        let rounded = size.div_ceil(page) * page;
        assert_ne!(
            size, rounded,
            "the size of the test frame is not a multiple of the page size"
        );
        for frame in [
            Frame::new(width, height).expect("frame"),
            Frame::new_strip(width, height).expect("strip frame"),
        ] {
            let section = host_duplicate(&frame);
            assert!(
                view_bytes(section, rounded).is_some(),
                "a view of the rounded size maps"
            );
            assert!(
                view_bytes(section, rounded + 1).is_none(),
                "a view past the rounded size does not map"
            );
            unsafe { CloseHandle(section) }.expect("close the duplicate");
        }
    }

    #[test]
    fn the_section_holds_the_drawn_rows_top_row_first_in_opaque_bgra() {
        let metrics = metrics(13.0, 1.0);
        let cell_width = metrics.cell_width as u32;
        let cell_height = metrics.cell_height as u32;
        let (width, height) = (cell_width * 3, cell_height * 2);
        let mut screen = screen(3, 2);
        screen.lines[1][2].bg = Some(Rgb([0x10, 0x80, 0xf0]));
        screen.lines[0][0].ch = Some("W".into());
        screen.lines[0][0].width = 1;
        for frame in [
            Frame::new(width, height).expect("frame"),
            Frame::new_strip(width, height).expect("strip frame"),
        ] {
            frame
                .draw_with_cursor(
                    &screen,
                    &metrics,
                    CursorRender {
                        visible: false,
                        ..CursorRender::default()
                    },
                )
                .expect("draw");
            let section = host_duplicate(&frame);
            let bytes =
                view_bytes(section, (width * 4 * height) as usize).expect("map the section");
            unsafe { CloseHandle(section) }.expect("close the duplicate");
            for y in 0..height {
                for x in 0..width {
                    let offset = ((y * width + x) * 4) as usize;
                    let pixel = frame.read_pixel(x, y).expect("pixel");
                    assert_eq!(
                        &bytes[offset..offset + 4],
                        &pixel,
                        "the section holds the pixel ({x}, {y}) of the frame"
                    );
                    assert_eq!(pixel[3], 255, "the pixel ({x}, {y}) is opaque");
                }
            }
            // The cell of the bottom row, right column, holds its background as B, G, R, A in the rows of the bottom.
            let pixel = frame
                .read_pixel(
                    cell_width * 2 + cell_width / 2,
                    cell_height + cell_height / 2,
                )
                .expect("pixel");
            assert_eq!(pixel, [0xf0, 0x80, 0x10, 0xff]);
            let ink = (0..cell_height)
                .flat_map(|y| (0..cell_width).map(move |x| (x, y)))
                .filter(|&(x, y)| frame.read_pixel(x, y) != frame.read_pixel(cell_width + 1, 1))
                .count();
            assert!(ink > 0, "the character of the top left cell has ink");
        }
    }

    #[test]
    fn the_image_token_names_the_handle_of_the_section() {
        let frame = Frame::new(8, 4).expect("frame");
        let token = image_token(&frame).expect("token");
        assert!(
            token.descriptor.is_none(),
            "no descriptor travels on Windows"
        );
        let handle = frame.section_handle();
        assert!(handle > 0, "the handle value is a positive integer");
        assert_eq!(
            token.token,
            serde_json::json!({"kind": "section", "handle": handle})
        );
        // The handle stays the same object for each token of the frame, until the frame is dropped.
        assert_eq!(image_token(&frame).expect("token").token, token.token);
    }
}
