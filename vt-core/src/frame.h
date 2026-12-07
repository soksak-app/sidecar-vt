#ifndef SOKSAK_FRAME_H
#define SOKSAK_FRAME_H

// The native frame interface. platform/darwin/frame.m implements it with CoreText and IOSurface,
// platform/linux/frame.c with pango, cairo and a sealed memfd, and platform/windows/frame.c with GDI, Uniscribe and a
// section backed by the paging file (docs/spec/vt-core.md#windows-platform); vt-core/src/frame.rs calls it.

#include <stdint.h>
#include <stddef.h>
#include <string.h>

// The terminal font, made from an installed family name or from the system fixed-pitch font.
struct FrameFont;
typedef struct FrameFont FrameFont;

typedef struct {
    uint32_t width;
    uint32_t height;
    uint32_t cell_width;
    uint32_t cell_height;
    double font_size;
    const FrameFont *font; // the font that measures the cells and draws the characters
    double ascent;
    double descent;
    double leading;
} Metrics;

typedef struct {
    uint32_t col;
    uint32_t row;
    uint32_t width;
    const uint8_t *ch;
    uint32_t ch_len;
    uint8_t fg[3];
    uint8_t bg[3];
    uint8_t has_fg;
    uint8_t has_bg;
    uint8_t inverse;
    uint8_t underline;
} Cell;

typedef struct {
    uint32_t width;
    uint32_t height;
    uint32_t cursor_col;
    uint32_t cursor_row;
    Cell *cells;
    uint32_t cell_count;
    uint8_t cursor_visible;
    uint8_t cursor_blink_visible;
    uint8_t cursor_shape; // 0 block, 1 underline, 2 beam, 3 hollow block, 4 hidden
    uint8_t default_foreground[3];
    uint8_t default_background[3];
    uint8_t default_cursor[3];
    uint32_t cursor_width; // the columns of the character at the cursor: 2 for a wide character
} Screen;

typedef struct {
    uint32_t row;
    uint32_t col;
    uint32_t width;
    uint32_t font_run_count;
    uint8_t foreground[3];
    uint8_t background[3];
    uint8_t has_ink;
    uint8_t has_underline;
    double ink_x;
    double ink_y;
    double ink_width;
    double ink_height;
    double underline_x;
    double underline_y;
    double underline_width;
    double underline_height;
} RenderCell;

typedef struct {
    RenderCell *cells;
    uint32_t cell_capacity;
    uint32_t cell_count;
    size_t bytes_per_row;
    double ascent;
    double descent;
    double leading;
    double underline_position;
    double underline_thickness;
    uint8_t cursor_visible;
    uint8_t cursor_blend_difference;
    uint8_t cursor_color[3];
    double cursor_x;
    double cursor_y;
    double cursor_width;
    double cursor_height;
    double cursor_border;
} RenderOutput;

typedef struct {
    const uint8_t *data;
    uint32_t data_len;
    uint32_t x;
    int32_t y;
    uint32_t width;
    uint32_t height;
    uint8_t preserve_aspect_ratio;
    uint8_t visible;
} InlineImageRaster;

// The opaque frame, which the implementation of each platform defines.
struct Frame;
typedef struct Frame Frame;

// Creates a frame of the given pixel size. Returns NULL on failure.
Frame* frame_new(uint32_t width_px, uint32_t height_px);

// Creates a frame of the given pixel size that keeps a strip per screen row and redraws only the strips of changed rows.
// Returns NULL on failure.
Frame* frame_new_strip(uint32_t width_px, uint32_t height_px);

#ifdef SOKSAK_DIAGNOSTICS
// The count of strips that the last draw of a strip frame drew.
uint32_t frame_strips_drawn(Frame *frame);
#endif

#ifdef __APPLE__
// The global identifier of the IOSurface that the last draw drew into.
uint32_t frame_id(Frame *frame);

// Copies the 16-byte nonce of that IOSurface into buf, which holds at least 16 bytes.
void frame_nonce(Frame *frame, uint8_t *buf);
#endif

#ifdef __linux__
// The descriptor of the sealed memfd that the frame draws into (core docs/spec/native-surfaces.md#image-frames-on-linux).
// The frame owns it; a caller that sends it sends a duplicate.
int frame_descriptor(Frame *frame);
#endif

#ifdef _WIN32
// The handle of the section backed by the paging file that the frame draws into (core
// docs/spec/native-surfaces.md#image-frames-on-windows). The frame owns it, and the host duplicates it from this process.
void *frame_section(Frame *frame);
#endif

// Draws the screen into the frame. Returns 0 on success, -1 on failure, and -3 when a strip frame is asked for render
// metadata.
int frame_draw(Frame *frame, Screen *screen, Metrics *metrics);
int frame_draw_with_inline_images(Frame *frame, Screen *screen, Metrics *metrics,
                                  InlineImageRaster *images, uint32_t image_count,
                                  RenderOutput *render_output);
// Returns 1 when the image decoder of the platform decodes the data of an inline image, and 0 otherwise.
int frame_inline_image_drawn_height(const uint8_t *data, size_t length, uint32_t width, uint32_t height,
                                    uint8_t preserve_aspect_ratio, uint32_t *drawn_height);

// Releases the frame and its surfaces.
void frame_drop(Frame *frame);

// Creates the system fixed-pitch font of the user. Returns NULL when it cannot be created.
FrameFont *frame_font_system_monospace(void);
// Creates the installed font whose family name equals family. Returns NULL when there is none.
FrameFont *frame_font_named(const char *family);
void frame_font_drop(FrameFont *font);
// Returns the family name of the font as a UTF-8 string from malloc, which the caller frees.
char *frame_font_family(const FrameFont *font);

// Measures the cells of the font at font_size points and the scale. The cell width is the advance of 'M'.
Metrics frame_metrics(const FrameFont *font, double font_size, double scale);

// Reads the BGRA value of the pixel at (x, y) into out, which holds at least 4 bytes. Returns 0 on success, -1 on failure.
int frame_pixel(Frame *frame, uint32_t x, uint32_t y, uint8_t *out);

#endif // SOKSAK_FRAME_H
