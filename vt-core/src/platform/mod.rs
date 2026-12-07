//! The platform code. Each operating system implements the same modules under `platform/<os>/`, and the rest of the
//! crate reaches them through the names that this module exports. The modules that macOS and Linux share, because both
//! are Unix systems with the same calls, live under `platform/unix/`; Windows names an operation that it does not
//! implement in `platform/windows/unsupported.rs`.

#[cfg(target_os = "macos")]
pub mod darwin;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod pty;
#[cfg(unix)]
pub mod unix;
#[cfg(windows)]
pub mod windows;

#[cfg(target_os = "macos")]
pub use crate::platform::darwin::{
    file_watch, locale, process_group, process_info, process_watch, stall_sample,
};
#[cfg(target_os = "linux")]
pub use crate::platform::linux::{
    file_watch, locale, process_group, process_info, process_watch, stall_sample,
};
#[cfg(unix)]
pub use crate::platform::unix::{account, files, service_transport, system};
#[cfg(windows)]
pub use crate::platform::windows::{
    account, file_watch, files, locale, process_group, process_info, process_watch,
    service_transport, stall_sample, system,
};

#[cfg(target_os = "macos")]
pub(crate) use crate::platform::darwin::frame::image_token;
#[cfg(target_os = "macos")]
pub(crate) use crate::platform::darwin::pending_input::pending_input;
#[cfg(target_os = "linux")]
pub(crate) use crate::platform::linux::frame::image_token;
#[cfg(target_os = "linux")]
pub(crate) use crate::platform::linux::unsupported::pending_input;
#[cfg(windows)]
pub(crate) use crate::platform::windows::frame::image_token;
#[cfg(windows)]
pub(crate) use crate::platform::windows::unsupported::pending_input;

/// The descriptor that travels with the line of an image envelope on the connection of the persistent service: the sealed
/// memfd of a frame on Linux (core docs/spec/native-surfaces.md#image-frames-on-linux). macOS sends none.
#[cfg(unix)]
pub type Descriptor = std::os::fd::OwnedFd;

/// No descriptor travels with a line on Windows: the token of an image envelope names the handle of its section, which the
/// host pulls from this process (core docs/spec/native-surfaces.md#image-frames-on-windows), so this type has no value.
#[cfg(windows)]
pub enum Descriptor {}

pub use crate::frame::{
    FontSelection, Frame, Metrics, TerminalFont, default_font, metrics, metrics_for,
    resolve_font_list,
};

pub struct ImageState {
    pub name: String,
    pub generation: u64,
    pub raster: u64,
    pub frame: Frame,
    pub metrics: Metrics,
    pub sequence: u32,
    pub render: Option<serde_json::Value>,
    pub pending_draw: bool,
    pub dirty: bool,
    /// Whether the host draws the region (core docs/spec/native-surfaces.md#image-regions). While
    /// it does not, the surface draws no raster and sends no screen, and changes stay dirty.
    pub drawing: bool,
    pub width_px: u32,
    pub height_px: u32,
    pub scale: f32,
    pub theme: crate::palette::TerminalTheme,
    pub inline_images: Vec<crate::protocol::InlineImagePlacement>,
    /// The page events sent with the next presentation. The state of an inline image changes
    /// together with the raster that drew it.
    pub presentation_events: Vec<String>,
    /// The time the pending transfer was sent. This is the instrument of the consumed wait time
    /// (V5-104).
    pub sent_at: Option<std::time::Instant>,
    /// Whether a frame request waits for the tick of the host (core
    /// docs/spec/native-surfaces.md#copy-path-frames).
    pub frame_wanted: bool,
    /// The cursor and scrollback of the last `view` event, so that a frame that keeps both sends none.
    pub view_sent: Option<serde_json::Value>,
    /// The store of the connection that carries a transfer image awaiting a reply. If the surface
    /// releases this state before the reply, it hands the transfer image to that store.
    pub carrier: Option<std::sync::Arc<crate::protocol::TransferStore>>,
    /// The session whose screen this raster draws, which the event of a frame names.
    pub session: Option<String>,
}

/// The raster that the host sets with configure: name, generation, raster number, pixel size, and
/// scale.
#[derive(Debug, Clone)]
pub struct ImageConfiguration {
    pub name: String,
    pub generation: u64,
    pub raster: u64,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

impl ImageState {
    /// Creates the image state of a surface. Its frame is a strip frame; a frame that collects render metadata is a
    /// CoreGraphics frame, the only frame that reports it.
    pub fn new(
        configuration: &ImageConfiguration,
        font: &std::sync::Arc<TerminalFont>,
        font_size: f32,
        render_metadata: bool,
    ) -> Result<ImageState, String> {
        let ImageConfiguration {
            name,
            generation,
            raster,
            width: width_px,
            height: height_px,
            scale,
        } = configuration.clone();
        let frame = if render_metadata {
            Frame::new(width_px, height_px)
        } else {
            Frame::new_strip(width_px, height_px)
        }
        .ok_or_else(|| format!("frame creation failed for {width_px}x{height_px}"))?;
        let device_metrics = metrics_for(font, font_size, scale)?;
        Ok(ImageState {
            name,
            generation,
            raster,
            frame,
            metrics: device_metrics,
            sequence: 0,
            render: None,
            pending_draw: false,
            dirty: false,
            drawing: true,
            width_px,
            height_px,
            scale,
            theme: crate::palette::TerminalTheme::dark(),
            inline_images: Vec::new(),
            presentation_events: Vec::new(),
            sent_at: None,
            frame_wanted: false,
            view_sent: None,
            carrier: None,
            session: None,
        })
    }

    pub fn selection_cell(&self, x: f64, y: f64) -> Result<(u16, u16), String> {
        if !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 {
            return Err("selection coordinates must be finite and non-negative".to_string());
        }
        let cell_width = f64::from(self.metrics.cell_width) / f64::from(self.scale);
        let cell_height = f64::from(self.metrics.cell_height) / f64::from(self.scale);
        if cell_width <= 0.0 || cell_height <= 0.0 {
            return Err("selection cell metrics are unavailable".to_string());
        }
        let cols = (self.width_px as f32 / self.metrics.cell_width) as u16;
        let rows = (self.height_px as f32 / self.metrics.cell_height) as u16;
        if cols == 0 || rows == 0 {
            return Err("the terminal region holds no whole cell".to_string());
        }
        // The region has a margin smaller than one cell after the last complete column and row, and
        // the page view follows a resize before the region does, so a point can lie past the
        // region. Such a point belongs to the nearest cell.
        let col = ((x / cell_width).floor() as u16).min(cols - 1);
        let row = ((y / cell_height).floor() as u16).min(rows - 1);
        Ok((col, row))
    }

    /// The cell boundary and row of a selection point. The point moves to the nearest cell boundary
    /// in its row, so the pointer must pass the horizontal middle of a cell for that cell to be
    /// selected. Boundaries run from 0 to the column count, and the margin after the last column is
    /// the right boundary of the last column.
    pub fn selection_edge(&self, x: f64, y: f64) -> Result<(u16, u16), String> {
        let (_, row) = self.selection_cell(x, y)?;
        let cell_width = f64::from(self.metrics.cell_width) / f64::from(self.scale);
        let cols = (self.width_px as f32 / self.metrics.cell_width) as u16;
        let edge = ((x / cell_width + 0.5).floor() as u16).min(cols);
        Ok((edge, row))
    }
}
