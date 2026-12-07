// The native frame of Windows (vt-core/src/frame.h) before its drawing exists: no frame and no font is created, so each
// creation answers its failure and vt-core/src/frame.rs reports it (docs/spec/vt-core.md#windows-platform).

#include "frame.h"

Frame *frame_new(uint32_t width_px, uint32_t height_px) {
    (void)width_px;
    (void)height_px;
    return NULL;
}

Frame *frame_new_strip(uint32_t width_px, uint32_t height_px) {
    (void)width_px;
    (void)height_px;
    return NULL;
}

#ifdef SOKSAK_DIAGNOSTICS
uint32_t frame_strips_drawn(Frame *frame) {
    (void)frame;
    return 0;
}
#endif

void *frame_section(Frame *frame) {
    (void)frame;
    return NULL;
}

int frame_draw(Frame *frame, Screen *screen, Metrics *metrics) {
    (void)frame;
    (void)screen;
    (void)metrics;
    return -1;
}

int frame_draw_with_inline_images(Frame *frame, Screen *screen, Metrics *metrics, InlineImageRaster *images,
                                  uint32_t image_count, RenderOutput *render_output) {
    (void)frame;
    (void)screen;
    (void)metrics;
    (void)images;
    (void)image_count;
    (void)render_output;
    return -1;
}

int frame_inline_image_drawn_height(const uint8_t *data, size_t length, uint32_t width, uint32_t height,
                                    uint8_t preserve_aspect_ratio, uint32_t *drawn_height) {
    (void)data;
    (void)length;
    (void)width;
    (void)height;
    (void)preserve_aspect_ratio;
    (void)drawn_height;
    return 0;
}

void frame_drop(Frame *frame) {
    (void)frame;
}

FrameFont *frame_font_system_monospace(void) {
    return NULL;
}

FrameFont *frame_font_named(const char *family) {
    (void)family;
    return NULL;
}

void frame_font_drop(FrameFont *font) {
    (void)font;
}

char *frame_font_family(const FrameFont *font) {
    (void)font;
    return NULL;
}

Metrics frame_metrics(const FrameFont *font, double font_size, double scale) {
    Metrics metrics = {0};
    (void)font;
    (void)font_size;
    (void)scale;
    return metrics;
}

int frame_pixel(Frame *frame, uint32_t x, uint32_t y, uint8_t *out) {
    (void)frame;
    (void)x;
    (void)y;
    (void)out;
    return -1;
}
