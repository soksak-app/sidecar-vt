// The native frame of Linux (vt-core/src/frame.h). It draws the screen with pango and cairo into a memfd that the frame
// creates with MFD_ALLOW_SEALING, sizes to width x 4 x height bytes and seals with F_SEAL_SHRINK and F_SEAL_GROW, so the
// host maps and copies it (core docs/spec/native-surfaces.md#image-frames-on-linux). Its pixels are the CAIRO_FORMAT_ARGB32
// of cairo, which a little-endian machine stores as premultiplied B, G, R, A, the bgra8 format of the image envelope.
// fontconfig finds the fonts, pango shapes each cell and chooses the fallback font of a character that the terminal font
// lacks, and gdk-pixbuf decodes the inline images. Every rectangle that the draw computes is in the coordinates of the
// macOS frame, with the origin at the bottom left, so both frames report the same render metadata
// (vt-core/src/frame.rs); fill_rect converts a rectangle to the top-left coordinates of cairo.

#define _GNU_SOURCE
#include "frame.h"

#include <cairo.h>
#include <fcntl.h>
#include <fontconfig/fontconfig.h>
#include <gdk-pixbuf/gdk-pixbuf.h>
#include <math.h>
#include <pango/pangocairo.h>
#include <stdbool.h>
#include <stdlib.h>
#include <sys/mman.h>
#include <unistd.h>

// The font owns its pango description and the family name that fontconfig matched.
struct FrameFont {
    PangoFontDescription *description;
    char *family;
};

struct Frame {
    // The sealed memfd and its shared mapping, which the draw writes and the host copies.
    int descriptor;
    uint8_t *pixels;
    uint32_t width;
    uint32_t height;
    // The strips of a strip frame: a buffer of the frame size that holds row r at the rows of row r, and the overlay into
    // which the draw composites the inline images over a copy of the strip pixels under them. NULL for a full frame.
    uint8_t *strips;
    uint8_t *overlay;
    // The serialized cells of each row as its strip was drawn, and the configuration the strips were drawn with.
    uint8_t **rows;
    size_t *row_lengths;
    uint32_t row_count;
    uint8_t *configuration;
    size_t configuration_length;
    uint32_t strips_drawn;
};

// A growable byte buffer for the serialized rows, the configuration and the rectangles of a composition.
typedef struct {
    uint8_t *bytes;
    size_t length;
    size_t capacity;
    bool failed;
} Buffer;

static void buffer_append(Buffer *buffer, const void *bytes, size_t length) {
    if (buffer->failed) return;
    if (buffer->length + length > buffer->capacity) {
        size_t capacity = buffer->capacity ? buffer->capacity : 64;
        while (capacity < buffer->length + length) capacity *= 2;
        uint8_t *grown = realloc(buffer->bytes, capacity);
        if (!grown) {
            buffer->failed = true;
            return;
        }
        buffer->bytes = grown;
        buffer->capacity = capacity;
    }
    memcpy(buffer->bytes + buffer->length, bytes, length);
    buffer->length += length;
}

static void buffer_free(Buffer *buffer) {
    free(buffer->bytes);
    buffer->bytes = NULL;
    buffer->length = buffer->capacity = 0;
}

// A rectangle of rows y and columns x in the coordinates of the frame with the origin at the bottom left.
typedef struct {
    double x;
    double y;
    double width;
    double height;
} Rect;

static Rect rect_make(double x, double y, double width, double height) {
    Rect rect = {x, y, width, height};
    return rect;
}

static void set_rgb(cairo_t *cr, const uint8_t rgb[3]) {
    cairo_set_source_rgb(cr, rgb[0] / 255.0, rgb[1] / 255.0, rgb[2] / 255.0);
}

static void fill_rect(cairo_t *cr, const Frame *frame, Rect rect) {
    cairo_rectangle(cr, rect.x, (double)frame->height - rect.y - rect.height, rect.width, rect.height);
    cairo_fill(cr);
}

// Creates the memfd of a frame of the given size, sealed against shrinking and growing, and maps it. Returns false on
// failure, with nothing left open.
static bool frame_target_create(Frame *frame) {
    size_t size = (size_t)frame->width * 4 * frame->height;
    int descriptor = memfd_create("soksak-vt-frame", MFD_CLOEXEC | MFD_ALLOW_SEALING);
    if (descriptor < 0) return false;
    if (ftruncate(descriptor, (off_t)size) != 0 || fcntl(descriptor, F_ADD_SEALS, F_SEAL_SHRINK | F_SEAL_GROW) != 0) {
        close(descriptor);
        return false;
    }
    void *pixels = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, descriptor, 0);
    if (pixels == MAP_FAILED) {
        close(descriptor);
        return false;
    }
    frame->descriptor = descriptor;
    frame->pixels = pixels;
    return true;
}

static Frame *frame_create(uint32_t width_px, uint32_t height_px) {
    // A cairo image surface holds at most 32767 pixels in each direction, the limit that the host also checks.
    if (width_px == 0 || height_px == 0 || width_px > 32767 || height_px > 32767) return NULL;
    Frame *frame = calloc(1, sizeof(Frame));
    if (!frame) return NULL;
    frame->descriptor = -1;
    frame->width = width_px;
    frame->height = height_px;
    if (!frame_target_create(frame)) {
        free(frame);
        return NULL;
    }
    return frame;
}

Frame *frame_new(uint32_t width_px, uint32_t height_px) {
    return frame_create(width_px, height_px);
}

Frame *frame_new_strip(uint32_t width_px, uint32_t height_px) {
    Frame *frame = frame_create(width_px, height_px);
    if (!frame) return NULL;
    size_t size = (size_t)width_px * 4 * height_px;
    frame->strips = calloc(1, size);
    frame->overlay = calloc(1, size);
    if (!frame->strips || !frame->overlay) {
        frame_drop(frame);
        return NULL;
    }
    return frame;
}

int frame_descriptor(Frame *frame) {
    return frame ? frame->descriptor : -1;
}

#ifdef SOKSAK_DIAGNOSTICS
uint32_t frame_strips_drawn(Frame *frame) {
    return frame->strips_drawn;
}
#endif

// Decodes the first image of the data with gdk-pixbuf into a cairo image surface, or returns NULL when the data is
// missing or does not decode.
static cairo_surface_t *image_decode(const uint8_t *data, size_t length) {
    if (!data || length == 0) return NULL;
    GdkPixbufLoader *loader = gdk_pixbuf_loader_new();
    if (!loader) return NULL;
    bool written = gdk_pixbuf_loader_write(loader, data, length, NULL);
    bool closed = gdk_pixbuf_loader_close(loader, NULL);
    GdkPixbuf *pixbuf = written && closed ? gdk_pixbuf_loader_get_pixbuf(loader) : NULL;
    if (!pixbuf || gdk_pixbuf_get_colorspace(pixbuf) != GDK_COLORSPACE_RGB || gdk_pixbuf_get_bits_per_sample(pixbuf) != 8) {
        g_object_unref(loader);
        return NULL;
    }
    int width = gdk_pixbuf_get_width(pixbuf);
    int height = gdk_pixbuf_get_height(pixbuf);
    int channels = gdk_pixbuf_get_n_channels(pixbuf);
    bool alpha = gdk_pixbuf_get_has_alpha(pixbuf);
    cairo_surface_t *surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, width, height);
    if (cairo_surface_status(surface) != CAIRO_STATUS_SUCCESS) {
        cairo_surface_destroy(surface);
        g_object_unref(loader);
        return NULL;
    }
    cairo_surface_flush(surface);
    const uint8_t *source = gdk_pixbuf_read_pixels(pixbuf);
    int source_stride = gdk_pixbuf_get_rowstride(pixbuf);
    uint8_t *target = cairo_image_surface_get_data(surface);
    int target_stride = cairo_image_surface_get_stride(surface);
    for (int y = 0; y < height; y++) {
        const uint8_t *from = source + (size_t)y * source_stride;
        uint32_t *to = (uint32_t *)(target + (size_t)y * target_stride);
        for (int x = 0; x < width; x++) {
            const uint8_t *pixel = from + (size_t)x * channels;
            uint32_t a = alpha ? pixel[3] : 255;
            uint32_t r = (pixel[0] * a + 127) / 255;
            uint32_t g = (pixel[1] * a + 127) / 255;
            uint32_t b = (pixel[2] * a + 127) / 255;
            to[x] = (a << 24) | (r << 16) | (g << 8) | b;
        }
    }
    cairo_surface_mark_dirty(surface);
    g_object_unref(loader);
    return surface;
}

// The size at which a frame draws an image. False when the image has no area at that size.
static bool inline_image_drawn_size(cairo_surface_t *image, uint32_t requested_width, uint32_t requested_height,
                                    uint8_t preserve_aspect_ratio, double *drawn_width, double *drawn_height) {
    double natural_width = cairo_image_surface_get_width(image);
    double natural_height = cairo_image_surface_get_height(image);
    double width = requested_width ? requested_width : natural_width;
    double height = requested_height ? requested_height : natural_height;
    if (preserve_aspect_ratio) {
        if (requested_width && !requested_height) {
            height = width * natural_height / natural_width;
        } else if (!requested_width && requested_height) {
            width = height * natural_width / natural_height;
        }
    }
    *drawn_width = width;
    *drawn_height = height;
    return width > 0 && height > 0;
}

int frame_inline_image_drawn_height(const uint8_t *data, size_t length, uint32_t width, uint32_t height,
                                    uint8_t preserve_aspect_ratio, uint32_t *drawn_height) {
    cairo_surface_t *image = image_decode(data, length);
    if (!image) return 0;
    double size[2] = {0, 0};
    bool drawable = inline_image_drawn_size(image, width, height, preserve_aspect_ratio, &size[0], &size[1]);
    cairo_surface_destroy(image);
    if (!drawable) return 0;
    *drawn_height = (uint32_t)ceil(size[1]);
    return 1;
}

// An image whose origin is past the frame has no pixel to draw. Both draws skip it.
static bool inline_image_outside(const Frame *frame, const InlineImageRaster *raster) {
    return raster->x >= frame->width || (int64_t)raster->y >= (int64_t)frame->height;
}

// Decodes an inline image and gives the size at which the frame draws it, or returns NULL when the data is missing or
// does not decode. Both draws use it, so they refuse and size the same images.
static cairo_surface_t *inline_image_decode(const InlineImageRaster *raster, double *drawn_width, double *drawn_height) {
    cairo_surface_t *image = image_decode(raster->data, raster->data_len);
    if (!image) return NULL;
    if (!inline_image_drawn_size(image, raster->width, raster->height, raster->preserve_aspect_ratio, drawn_width,
                                 drawn_height)) {
        cairo_surface_destroy(image);
        return NULL;
    }
    return image;
}

// Paints an image scaled to its drawn size with its top left at (x, y) of the top-left coordinates of cairo.
static void image_paint(cairo_t *cr, cairo_surface_t *image, double x, double y, double width, double height) {
    cairo_save(cr);
    cairo_rectangle(cr, x, y, width, height);
    cairo_clip(cr);
    cairo_translate(cr, x, y);
    cairo_scale(cr, width / cairo_image_surface_get_width(image), height / cairo_image_surface_get_height(image));
    cairo_set_source_surface(cr, image, 0, 0);
    cairo_paint(cr);
    cairo_restore(cr);
}

// A pango context for a cairo context, with the font options and the transformation of that context. The metrics and the
// draw create their contexts the same way, so they measure the same glyphs.
static PangoContext *context_create(cairo_t *cr) {
    PangoContext *context = pango_cairo_create_context(cr);
    if (!context) return NULL;
    pango_context_set_round_glyph_positions(context, FALSE);
    // The metrics of the font are its design metrics at the size, as CoreText gives them: hinted metrics round the ascent
    // and the descent each to whole pixels, so a font twice as large would not make a cell twice as high.
    cairo_font_options_t *options = cairo_font_options_create();
    cairo_font_options_set_hint_metrics(options, CAIRO_HINT_METRICS_OFF);
    pango_cairo_context_set_font_options(context, options);
    cairo_font_options_destroy(options);
    return context;
}

// The description of a font at a size in device pixels.
static PangoFontDescription *description_at(const FrameFont *font, double size) {
    PangoFontDescription *description = pango_font_description_copy(font->description);
    pango_font_description_set_absolute_size(description, size * PANGO_SCALE);
    return description;
}

int frame_draw(Frame *frame, Screen *screen, Metrics *metrics) {
    return frame_draw_with_inline_images(frame, screen, metrics, NULL, 0, NULL);
}

#ifdef SOKSAK_DIAGNOSTICS
static void store_cell_bounds(RenderCell *cell, Rect bounds) {
    if (!cell || bounds.width <= 0 || bounds.height <= 0) return;
    cell->has_ink = 1;
    cell->ink_x = bounds.x;
    cell->ink_y = bounds.y;
    cell->ink_width = bounds.width;
    cell->ink_height = bounds.height;
}
#endif

// Draws the screen with pango and cairo into pixels, which have the size of the frame. Without a row selection it draws the
// whole frame: the background, every cell, the inline images and the cursor. With a selection (one flag per screen row) it
// draws only the selected rows, each from a fill of its row box with the default background, as the strips of a strip
// frame; the frame then composes the images and the cursor itself.
static int frame_draw_cairo(Frame *frame, uint8_t *pixels, Screen *screen, Metrics *metrics, InlineImageRaster *images,
                            uint32_t image_count, RenderOutput *render_output, const uint8_t *rows) {
#ifdef SOKSAK_DIAGNOSTICS
    if (render_output && (!render_output->cells || render_output->cell_capacity < screen->cell_count)) return -1;
#else
    (void)render_output;
#endif
    if (!metrics->font) return -1;
    size_t bytes_per_row = (size_t)frame->width * 4;
    cairo_surface_t *surface = cairo_image_surface_create_for_data(pixels, CAIRO_FORMAT_ARGB32, (int)frame->width,
                                                                   (int)frame->height, (int)bytes_per_row);
    if (cairo_surface_status(surface) != CAIRO_STATUS_SUCCESS) {
        cairo_surface_destroy(surface);
        return -1;
    }
    cairo_t *cr = cairo_create(surface);
    PangoContext *context = cairo_status(cr) == CAIRO_STATUS_SUCCESS ? context_create(cr) : NULL;
    PangoLayout *layout = context ? pango_layout_new(context) : NULL;
    if (!layout) {
        if (context) g_object_unref(context);
        cairo_destroy(cr);
        cairo_surface_destroy(surface);
        return -1;
    }
    PangoFontDescription *description = description_at(metrics->font, metrics->font_size);
    pango_layout_set_font_description(layout, description);
    PangoFontMetrics *font_metrics = pango_context_get_metrics(context, description, NULL);
    pango_font_description_free(description);
    double descent = metrics->descent;
    // pango states the position of the top of the underline above the baseline; the macOS frame and the render metadata
    // state its middle, as CoreText does.
    double underline_thickness = pango_font_metrics_get_underline_thickness(font_metrics) / (double)PANGO_SCALE;
    double underline_position =
        pango_font_metrics_get_underline_position(font_metrics) / (double)PANGO_SCALE - underline_thickness / 2;
    pango_font_metrics_unref(font_metrics);
#ifdef SOKSAK_DIAGNOSTICS
    if (render_output) {
        render_output->cell_count = screen->cell_count;
        render_output->bytes_per_row = bytes_per_row;
        render_output->ascent = metrics->ascent;
        render_output->descent = descent;
        render_output->leading = metrics->leading;
        render_output->underline_position = underline_position;
        render_output->underline_thickness = underline_thickness;
    }
#endif

    set_rgb(cr, screen->default_background);
    if (!rows) {
        fill_rect(cr, frame, rect_make(0, 0, frame->width, frame->height));
    } else {
        for (uint32_t row = 0; row < screen->height; row++) {
            if (!rows[row]) continue;
            fill_rect(cr, frame,
                      rect_make(0, (double)frame->height - ((double)row + 1.0) * metrics->cell_height, frame->width,
                                metrics->cell_height));
        }
        // The margin below the rows holds the default background, so the strips cover the whole frame.
        double rows_height = (double)screen->height * metrics->cell_height;
        if (rows_height < (double)frame->height) {
            fill_rect(cr, frame, rect_make(0, 0, frame->width, (double)frame->height - rows_height));
        }
    }

    // Each row is clipped to its row box, so ink that extends above or below its row stays in that row; the strip frame
    // draws the rows as separate strips and shows the same pixels.
    int64_t clipped_row = -1;
    for (uint32_t i = 0; i < screen->cell_count; i++) {
        Cell *cell = &screen->cells[i];
        if (rows && (cell->row >= screen->height || !rows[cell->row])) continue;
        double x = cell->col * (double)metrics->cell_width;
        double y = (double)frame->height - ((double)cell->row + 1.0) * metrics->cell_height;
        if ((int64_t)cell->row != clipped_row) {
            if (clipped_row >= 0) cairo_restore(cr);
            cairo_save(cr);
            cairo_rectangle(cr, 0, (double)frame->height - y - metrics->cell_height, frame->width, metrics->cell_height);
            cairo_clip(cr);
            clipped_row = cell->row;
        }
#ifdef SOKSAK_DIAGNOSTICS
        RenderCell *render_cell = NULL;
        if (render_output) {
            render_cell = &render_output->cells[i];
            memset(render_cell, 0, sizeof(*render_cell));
            render_cell->row = cell->row;
            render_cell->col = cell->col;
            render_cell->width = cell->width;
        }
#endif
        const uint8_t *foreground = cell->has_fg ? cell->fg : screen->default_foreground;
        const uint8_t *background = cell->has_bg ? cell->bg : screen->default_background;
        bool background_drawn = cell->has_bg;
        if (cell->inverse) {
            const uint8_t *swapped = background;
            background = foreground;
            foreground = swapped;
            // The macOS frame fills a cell whose color is not the default background object; an inverse cell always
            // has another color object.
            background_drawn = true;
        }
#ifdef SOKSAK_DIAGNOSTICS
        if (render_cell) {
            memcpy(render_cell->foreground, foreground, sizeof(render_cell->foreground));
            memcpy(render_cell->background, background, sizeof(render_cell->background));
        }
#endif
        // The default background was filled already.
        if (background_drawn) {
            set_rgb(cr, background);
            fill_rect(cr, frame, rect_make(x, y, metrics->cell_width * (double)cell->width, metrics->cell_height));
        }

        if (cell->ch_len > 0 && cell->width > 0) {
            if (!cell->ch) {
                if (clipped_row >= 0) cairo_restore(cr);
                g_object_unref(layout);
                g_object_unref(context);
                cairo_destroy(cr);
                cairo_surface_destroy(surface);
                return -1;
            }
            // A space draws no ink, so it needs no layout.
            bool space = cell->ch_len == 1 && cell->ch[0] == ' ';
            if (!space) {
                pango_layout_set_text(layout, (const char *)cell->ch, (int)cell->ch_len);
                PangoLayoutLine *line = pango_layout_get_line_readonly(layout, 0);
                if (!line) {
                    if (clipped_row >= 0) cairo_restore(cr);
                    g_object_unref(layout);
                    g_object_unref(context);
                    cairo_destroy(cr);
                    cairo_surface_destroy(surface);
                    return -1;
                }
#ifdef SOKSAK_DIAGNOSTICS
                if (render_cell) render_cell->font_run_count = g_slist_length(line->runs);
#endif
                PangoRectangle ink;
                PangoRectangle logical;
                pango_layout_get_extents(layout, &ink, &logical);
                // A wide character narrower than two cells (a fallback font of Hangul, for example) is centred in its
                // two cells without changing its size; a character wider than two cells starts at its cell.
                double offset = 0;
                if (cell->width == 2) {
                    double advance = logical.width / (double)PANGO_SCALE;
                    double span = metrics->cell_width * 2.0;
                    if (advance < span) offset = (span - advance) / 2;
                }
                // The baseline is descent above the bottom of the row, in the top-left coordinates of cairo.
                double baseline = (double)frame->height - (y + descent);
                double layout_top = baseline - pango_layout_get_baseline(layout) / (double)PANGO_SCALE;
#ifdef SOKSAK_DIAGNOSTICS
                if (render_cell) {
                    double ink_left = x + offset + ink.x / (double)PANGO_SCALE;
                    double ink_top = layout_top + ink.y / (double)PANGO_SCALE;
                    double ink_height = ink.height / (double)PANGO_SCALE;
                    store_cell_bounds(render_cell, rect_make(ink_left, (double)frame->height - ink_top - ink_height,
                                                             ink.width / (double)PANGO_SCALE, ink_height));
                }
#else
                (void)ink;
#endif
                set_rgb(cr, foreground);
                cairo_move_to(cr, x + offset, layout_top);
                pango_cairo_show_layout(cr, layout);
            }
        }

        // The underline spans the whole cell at the underline position and thickness of the font, no thinner than one
        // pixel.
        if (cell->underline && cell->width > 0) {
            double thickness = underline_thickness > 1.0 ? underline_thickness : 1.0;
            double top = y + descent + underline_position - thickness / 2;
            Rect underline = rect_make(x, top > y ? top : y, metrics->cell_width * (double)cell->width, thickness);
#ifdef SOKSAK_DIAGNOSTICS
            if (render_cell) {
                render_cell->has_underline = 1;
                render_cell->underline_x = underline.x;
                render_cell->underline_y = underline.y;
                render_cell->underline_width = underline.width;
                render_cell->underline_height = underline.height;
            }
#endif
            set_rgb(cr, foreground);
            fill_rect(cr, frame, underline);
        }
    }
    if (clipped_row >= 0) cairo_restore(cr);
    g_object_unref(layout);
    g_object_unref(context);

    for (uint32_t i = 0; !rows && i < image_count; i++) {
        InlineImageRaster *raster = &images[i];
        if (!raster->visible || inline_image_outside(frame, raster)) continue;
        double width = 0;
        double height = 0;
        cairo_surface_t *image = inline_image_decode(raster, &width, &height);
        if (!image) {
            cairo_destroy(cr);
            cairo_surface_destroy(surface);
            return -1;
        }
        image_paint(cr, image, raster->x, raster->y, width, height);
        cairo_surface_destroy(image);
    }

    // The cursor draws the one state that the service computed for this frame: the draw makes no timer or animation, and
    // a cursor outside the screen is not drawn.
    if (!rows && screen->cursor_visible && screen->cursor_blink_visible && screen->cursor_shape != 4 &&
        screen->cursor_col < screen->width && screen->cursor_row < screen->height) {
        double cursor_x = screen->cursor_col * (double)metrics->cell_width;
        double cursor_y = (double)frame->height - ((double)screen->cursor_row + 1.0) * metrics->cell_height;
        double cursor_width = metrics->cell_width * (double)screen->cursor_width;
        double cursor_height = metrics->cell_height;
#ifdef SOKSAK_DIAGNOSTICS
        if (render_output) {
            render_output->cursor_visible = 1;
            render_output->cursor_x = cursor_x;
            render_output->cursor_y = cursor_y;
            render_output->cursor_width = cursor_width;
            render_output->cursor_height = cursor_height;
            render_output->cursor_border = 0;
            render_output->cursor_blend_difference = screen->cursor_shape == 0;
            memcpy(render_output->cursor_color, screen->default_cursor, sizeof(render_output->cursor_color));
            if (screen->cursor_shape == 1) {
                render_output->cursor_height = 2.0;
            } else if (screen->cursor_shape == 2) {
                render_output->cursor_width = 2.0;
            } else if (screen->cursor_shape == 3) {
                render_output->cursor_border = 2.0;
            }
        }
#endif
        set_rgb(cr, screen->default_cursor);
        if (screen->cursor_shape == 1) {
            // The underline lies at the bottom of the cell.
            fill_rect(cr, frame, rect_make(cursor_x, cursor_y, cursor_width, 2.0));
        } else if (screen->cursor_shape == 2) {
            fill_rect(cr, frame, rect_make(cursor_x, cursor_y, 2.0, cursor_height));
        } else if (screen->cursor_shape == 0) {
            // A block fills its cells whatever the focus; the service already chose the unfocused shape (solid is a
            // block). The difference with white inverts the pixels under it.
            cairo_save(cr);
            cairo_set_operator(cr, CAIRO_OPERATOR_DIFFERENCE);
            cairo_set_source_rgb(cr, 1.0, 1.0, 1.0);
            fill_rect(cr, frame, rect_make(cursor_x, cursor_y, cursor_width, cursor_height));
            cairo_restore(cr);
        } else {
            double edge = 2.0;
            fill_rect(cr, frame, rect_make(cursor_x, cursor_y, cursor_width, edge));
            fill_rect(cr, frame, rect_make(cursor_x, cursor_y + cursor_height - edge, cursor_width, edge));
            fill_rect(cr, frame, rect_make(cursor_x, cursor_y + edge, edge, cursor_height - 2.0 * edge));
            fill_rect(cr, frame, rect_make(cursor_x + cursor_width - edge, cursor_y + edge, edge, cursor_height - 2.0 * edge));
        }
    }
#ifdef SOKSAK_DIAGNOSTICS
    else if (render_output) {
        render_output->cursor_visible = 0;
        render_output->cursor_blend_difference = 0;
        render_output->cursor_x = render_output->cursor_y = 0;
        render_output->cursor_width = render_output->cursor_height = 0;
        render_output->cursor_border = 0;
    }
#endif

    cairo_status_t status = cairo_status(cr);
    cairo_destroy(cr);
    cairo_surface_flush(surface);
    cairo_surface_destroy(surface);
    return status == CAIRO_STATUS_SUCCESS ? 0 : -1;
}

// A rectangle of pixels that a composition changes over the strips, in the order of the array: the overlay under an
// image, the color of a fill, or one minus the pixel for a difference fill, as the difference with white gives.
typedef enum { COMPOSE_OVERLAY, COMPOSE_FILL, COMPOSE_DIFFERENCE } ComposeKind;

typedef struct {
    uint32_t left;
    uint32_t top;
    uint32_t right;
    uint32_t bottom;
    uint8_t bgr[3];
    ComposeKind kind;
} ComposeRect;

// Appends a rectangle given in the bottom-left coordinates of the draw. It covers the pixels whose centres it contains, on
// its left and top edges but not on its right and bottom edges, and is clamped to the frame.
static void compose_append(Buffer *rects, const Frame *frame, Rect rect, const uint8_t rgb[3], ComposeKind kind) {
    double top = (double)frame->height - rect.y - rect.height;
    ComposeRect item = {
        .left = (uint32_t)fmax(ceil(rect.x - 0.5), 0.0),
        .top = (uint32_t)fmax(ceil(top - 0.5), 0.0),
        .right = (uint32_t)fmin(fmax(ceil(rect.x + rect.width - 0.5), 0.0), (double)frame->width),
        .bottom = (uint32_t)fmin(fmax(ceil(top + rect.height - 0.5), 0.0), (double)frame->height),
        .bgr = {rgb[2], rgb[1], rgb[0]},
        .kind = kind,
    };
    buffer_append(rects, &item, sizeof(item));
}

// Composites the visible inline images into the overlay: it copies the strip pixels of every image rectangle into the
// overlay first, so a later image that overlaps an earlier one keeps the earlier image under it, then paints every image in
// order as the full draw paints it, and appends the rectangle of each image, limited to the frame, to rects. An image that
// does not decode returns -1.
static int frame_draw_overlay(Frame *frame, InlineImageRaster *images, uint32_t image_count, Buffer *rects) {
    size_t bytes_per_row = (size_t)frame->width * 4;
    cairo_surface_t **decoded = image_count ? calloc(image_count, sizeof(cairo_surface_t *)) : NULL;
    double (*sizes)[2] = image_count ? calloc(image_count, sizeof(double[2])) : NULL;
    if (image_count && (!decoded || !sizes)) {
        free(decoded);
        free(sizes);
        return -1;
    }
    int result = 0;
    size_t first_rect = rects->length / sizeof(ComposeRect);
    for (uint32_t i = 0; result == 0 && i < image_count; i++) {
        InlineImageRaster *raster = &images[i];
        if (!raster->visible || inline_image_outside(frame, raster)) continue;
        cairo_surface_t *image = inline_image_decode(raster, &sizes[i][0], &sizes[i][1]);
        if (!image) {
            result = -1;
            break;
        }
        // Above the frame: no row of the image is on the frame.
        if (raster->y + ceil(sizes[i][1]) <= 0) {
            cairo_surface_destroy(image);
            continue;
        }
        decoded[i] = image;
        ComposeRect item = {
            .left = raster->x,
            .top = (uint32_t)(raster->y > 0 ? raster->y : 0),
            .right = (uint32_t)fmin((double)frame->width, raster->x + ceil(sizes[i][0])),
            .bottom = (uint32_t)fmin((double)frame->height, (double)raster->y + ceil(sizes[i][1])),
            .kind = COMPOSE_OVERLAY,
        };
        for (uint32_t y = item.top; y < item.bottom; y++) {
            memcpy(frame->overlay + y * bytes_per_row + item.left * 4, frame->strips + y * bytes_per_row + item.left * 4,
                   (size_t)(item.right - item.left) * 4);
        }
        buffer_append(rects, &item, sizeof(item));
    }
    if (result == 0 && rects->length / sizeof(ComposeRect) > first_rect) {
        cairo_surface_t *surface = cairo_image_surface_create_for_data(frame->overlay, CAIRO_FORMAT_ARGB32,
                                                                       (int)frame->width, (int)frame->height,
                                                                       (int)bytes_per_row);
        cairo_t *cr = cairo_create(surface);
        result = cairo_status(cr) == CAIRO_STATUS_SUCCESS ? 0 : -1;
        for (uint32_t i = 0; result == 0 && i < image_count; i++) {
            if (decoded[i]) image_paint(cr, decoded[i], images[i].x, images[i].y, sizes[i][0], sizes[i][1]);
        }
        cairo_destroy(cr);
        cairo_surface_flush(surface);
        cairo_surface_destroy(surface);
    }
    for (uint32_t i = 0; i < image_count; i++) {
        if (decoded[i]) cairo_surface_destroy(decoded[i]);
    }
    free(decoded);
    free(sizes);
    return rects->failed ? -1 : result;
}

// Copies the strips into the memfd of the frame and applies the rectangles.
static void frame_compose(Frame *frame, const Buffer *rects) {
    size_t bytes_per_row = (size_t)frame->width * 4;
    memcpy(frame->pixels, frame->strips, bytes_per_row * frame->height);
    const ComposeRect *items = (const ComposeRect *)rects->bytes;
    for (size_t i = 0; i < rects->length / sizeof(ComposeRect); i++) {
        const ComposeRect *rect = &items[i];
        for (uint32_t y = rect->top; y < rect->bottom; y++) {
            uint8_t *row = frame->pixels + y * bytes_per_row;
            if (rect->kind == COMPOSE_OVERLAY) {
                memcpy(row + rect->left * 4, frame->overlay + y * bytes_per_row + rect->left * 4,
                       (size_t)(rect->right - rect->left) * 4);
                continue;
            }
            for (uint32_t x = rect->left; x < rect->right; x++) {
                uint8_t *pixel = row + x * 4;
                for (int channel = 0; channel < 3; channel++) {
                    pixel[channel] = rect->kind == COMPOSE_FILL ? rect->bgr[channel] : 255 - pixel[channel];
                }
                pixel[3] = 255;
            }
        }
    }
}

static void frame_forget_rows(Frame *frame) {
    for (uint32_t row = 0; row < frame->row_count; row++) free(frame->rows[row]);
    free(frame->rows);
    free(frame->row_lengths);
    frame->rows = NULL;
    frame->row_lengths = NULL;
    frame->row_count = 0;
}

// Draws the screen from strips. The cell loop of the full draw draws the rows whose cells differ from the cells their
// strip was drawn with into the strips; frame_compose copies the strips into the memfd, which also fills the margin below
// the rows with the default background, copies the inline images that frame_draw_overlay composited, and draws the cursor
// with the fills of the full draw. It collects no render metadata (-3).
static int frame_draw_strips(Frame *frame, Screen *screen, Metrics *metrics, InlineImageRaster *images, uint32_t image_count,
                             RenderOutput *render_output) {
    if (render_output) return -3;
    // A change of the frame, the font or the default colors draws every strip.
    Buffer configuration = {0};
    buffer_append(&configuration, &frame->width, sizeof(frame->width));
    buffer_append(&configuration, &frame->height, sizeof(frame->height));
    buffer_append(&configuration, &screen->width, sizeof(screen->width));
    buffer_append(&configuration, &screen->height, sizeof(screen->height));
    buffer_append(&configuration, &metrics->cell_width, sizeof(metrics->cell_width));
    buffer_append(&configuration, &metrics->cell_height, sizeof(metrics->cell_height));
    buffer_append(&configuration, &metrics->font_size, sizeof(metrics->font_size));
    buffer_append(&configuration, &metrics->font, sizeof(metrics->font));
    buffer_append(&configuration, screen->default_foreground, 3);
    buffer_append(&configuration, screen->default_background, 3);
    if (configuration.failed) {
        buffer_free(&configuration);
        return -1;
    }
    if (!frame->configuration || frame->configuration_length != configuration.length ||
        memcmp(frame->configuration, configuration.bytes, configuration.length) != 0) {
        frame_forget_rows(frame);
        free(frame->configuration);
        frame->configuration = configuration.bytes;
        frame->configuration_length = configuration.length;
    } else {
        buffer_free(&configuration);
    }
    Buffer *cells = calloc(screen->height ? screen->height : 1, sizeof(Buffer));
    uint8_t *selection = calloc(screen->height ? screen->height : 1, 1);
    if (!cells || !selection) {
        free(cells);
        free(selection);
        return -1;
    }
    int result = 0;
    for (uint32_t i = 0; i < screen->cell_count; i++) {
        Cell *cell = &screen->cells[i];
        if (cell->row >= screen->height) {
            result = -1;
            break;
        }
        Buffer *data = &cells[cell->row];
        buffer_append(data, &cell->col, sizeof(cell->col));
        buffer_append(data, &cell->width, sizeof(cell->width));
        buffer_append(data, &cell->ch_len, sizeof(cell->ch_len));
        if (cell->ch_len > 0 && cell->ch) buffer_append(data, cell->ch, cell->ch_len);
        buffer_append(data, cell->fg, 3);
        buffer_append(data, cell->bg, 3);
        uint8_t flags[4] = {cell->has_fg, cell->has_bg, cell->inverse, cell->underline};
        buffer_append(data, flags, sizeof(flags));
    }
    uint32_t count = 0;
    for (uint32_t row = 0; result == 0 && row < screen->height; row++) {
        if (cells[row].failed) {
            result = -1;
            break;
        }
        if (row < frame->row_count && frame->row_lengths[row] == cells[row].length &&
            (cells[row].length == 0 || memcmp(frame->rows[row], cells[row].bytes, cells[row].length) == 0)) {
            continue;
        }
        selection[row] = 1;
        count++;
    }
    if (result == 0 && count > 0) {
        result = frame_draw_cairo(frame, frame->strips, screen, metrics, NULL, 0, NULL, selection);
        if (result != 0) {
            // A strip that failed holds unknown pixels, so the next draw draws every strip.
            frame_forget_rows(frame);
        } else {
            uint8_t **rows = calloc(screen->height ? screen->height : 1, sizeof(uint8_t *));
            size_t *lengths = calloc(screen->height ? screen->height : 1, sizeof(size_t));
            if (!rows || !lengths) {
                free(rows);
                free(lengths);
                frame_forget_rows(frame);
                result = -1;
            } else {
                frame_forget_rows(frame);
                for (uint32_t row = 0; row < screen->height; row++) {
                    rows[row] = cells[row].bytes;
                    lengths[row] = cells[row].length;
                    cells[row].bytes = NULL;
                }
                frame->rows = rows;
                frame->row_lengths = lengths;
                frame->row_count = screen->height;
            }
        }
    }
    for (uint32_t row = 0; row < screen->height; row++) buffer_free(&cells[row]);
    free(cells);
    free(selection);
    if (result != 0) return result;
    frame->strips_drawn = count;

    // The inline images are composited by the draw over a copy of the strip pixels under them, so their pixels equal the
    // full frame; frame_compose copies these rectangles over the strips.
    Buffer rects = {0};
    if (image_count > 0) {
        result = frame_draw_overlay(frame, images, image_count, &rects);
        if (result != 0) {
            buffer_free(&rects);
            return result;
        }
    }
    if (screen->cursor_visible && screen->cursor_blink_visible && screen->cursor_shape != 4 &&
        screen->cursor_col < screen->width && screen->cursor_row < screen->height) {
        double cursor_x = screen->cursor_col * (double)metrics->cell_width;
        double cursor_y = (double)frame->height - ((double)screen->cursor_row + 1.0) * metrics->cell_height;
        double cursor_width = metrics->cell_width * (double)screen->cursor_width;
        double cursor_height = metrics->cell_height;
        const uint8_t *color = screen->default_cursor;
        if (screen->cursor_shape == 1) {
            compose_append(&rects, frame, rect_make(cursor_x, cursor_y, cursor_width, 2.0), color, COMPOSE_FILL);
        } else if (screen->cursor_shape == 2) {
            compose_append(&rects, frame, rect_make(cursor_x, cursor_y, 2.0, cursor_height), color, COMPOSE_FILL);
        } else if (screen->cursor_shape == 0) {
            const uint8_t white[3] = {255, 255, 255};
            compose_append(&rects, frame, rect_make(cursor_x, cursor_y, cursor_width, cursor_height), white,
                           COMPOSE_DIFFERENCE);
        } else {
            double edge = 2.0;
            compose_append(&rects, frame, rect_make(cursor_x, cursor_y, cursor_width, edge), color, COMPOSE_FILL);
            compose_append(&rects, frame, rect_make(cursor_x, cursor_y + cursor_height - edge, cursor_width, edge), color,
                           COMPOSE_FILL);
            compose_append(&rects, frame, rect_make(cursor_x, cursor_y + edge, edge, cursor_height - 2.0 * edge), color,
                           COMPOSE_FILL);
            compose_append(&rects, frame,
                           rect_make(cursor_x + cursor_width - edge, cursor_y + edge, edge, cursor_height - 2.0 * edge),
                           color, COMPOSE_FILL);
        }
    }
    if (rects.failed) {
        buffer_free(&rects);
        return -1;
    }
    frame_compose(frame, &rects);
    buffer_free(&rects);
    return 0;
}

int frame_draw_with_inline_images(Frame *frame, Screen *screen, Metrics *metrics, InlineImageRaster *images,
                                  uint32_t image_count, RenderOutput *render_output) {
    if (!frame || !screen || !metrics) return -1;
    if (frame->strips) return frame_draw_strips(frame, screen, metrics, images, image_count, render_output);
    return frame_draw_cairo(frame, frame->pixels, screen, metrics, images, image_count, render_output, NULL);
}

void frame_drop(Frame *frame) {
    if (!frame) return;
    if (frame->pixels) munmap(frame->pixels, (size_t)frame->width * 4 * frame->height);
    if (frame->descriptor >= 0) close(frame->descriptor);
    free(frame->strips);
    free(frame->overlay);
    frame_forget_rows(frame);
    free(frame->configuration);
    free(frame);
}

// Matches a pattern with fontconfig and returns the family of the matched font, or NULL. When wanted is not NULL, the
// match counts only when one of the family names of the matched font equals it, because fontconfig answers every pattern
// with some font.
static char *matched_family(FcPattern *pattern, const char *wanted) {
    if (!FcConfigSubstitute(NULL, pattern, FcMatchPattern)) return NULL;
    FcDefaultSubstitute(pattern);
    FcResult result = FcResultNoMatch;
    FcPattern *match = FcFontMatch(NULL, pattern, &result);
    if (!match) return NULL;
    char *family = NULL;
    FcChar8 *name = NULL;
    for (int index = 0; FcPatternGetString(match, FC_FAMILY, index, &name) == FcResultMatch; index++) {
        if (!wanted || strcmp((const char *)name, wanted) == 0) {
            family = strdup(wanted ? wanted : (const char *)name);
            break;
        }
    }
    FcPatternDestroy(match);
    return family;
}

static FrameFont *font_with_family(char *family) {
    if (!family) return NULL;
    FrameFont *font = malloc(sizeof(FrameFont));
    PangoFontDescription *description = font ? pango_font_description_new() : NULL;
    if (!description) {
        free(font);
        free(family);
        return NULL;
    }
    pango_font_description_set_family(description, family);
    font->description = description;
    font->family = family;
    return font;
}

FrameFont *frame_font_system_monospace(void) {
    // The family monospace is the fixed-pitch font that the fontconfig configuration of the user names.
    FcPattern *pattern = FcNameParse((const FcChar8 *)"monospace");
    if (!pattern) return NULL;
    char *family = matched_family(pattern, NULL);
    FcPatternDestroy(pattern);
    return font_with_family(family);
}

FrameFont *frame_font_named(const char *family) {
    if (!family || family[0] == '\0') return NULL;
    FcPattern *pattern = FcPatternCreate();
    if (!pattern) return NULL;
    if (!FcPatternAddString(pattern, FC_FAMILY, (const FcChar8 *)family)) {
        FcPatternDestroy(pattern);
        return NULL;
    }
    char *matched = matched_family(pattern, family);
    FcPatternDestroy(pattern);
    return font_with_family(matched);
}

char *frame_font_family(const FrameFont *font) {
    if (!font) return NULL;
    return strdup(font->family);
}

void frame_font_drop(FrameFont *font) {
    if (!font) return;
    pango_font_description_free(font->description);
    free(font->family);
    free(font);
}

Metrics frame_metrics(const FrameFont *frame_font, double font_size, double scale) {
    Metrics metrics = {0};
    if (!frame_font) return metrics;
    double scaled_font_size = font_size * scale;
    cairo_surface_t *surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, 1, 1);
    cairo_t *cr = cairo_create(surface);
    PangoContext *context = cairo_status(cr) == CAIRO_STATUS_SUCCESS ? context_create(cr) : NULL;
    PangoLayout *layout = context ? pango_layout_new(context) : NULL;
    if (layout) {
        PangoFontDescription *description = description_at(frame_font, scaled_font_size);
        pango_layout_set_font_description(layout, description);
        // The cell width is the advance of 'M'.
        pango_layout_set_text(layout, "M", 1);
        PangoRectangle logical;
        pango_layout_get_extents(layout, NULL, &logical);
        PangoFontMetrics *font_metrics = pango_context_get_metrics(context, description, NULL);
        double ascent = pango_font_metrics_get_ascent(font_metrics) / (double)PANGO_SCALE;
        double descent = pango_font_metrics_get_descent(font_metrics) / (double)PANGO_SCALE;
        // The height of a line is ascent, descent and the line gap of the font; the leading is that gap.
        double height = pango_font_metrics_get_height(font_metrics) / (double)PANGO_SCALE;
        double leading = height > ascent + descent ? height - ascent - descent : 0;
        pango_font_metrics_unref(font_metrics);
        pango_font_description_free(description);
        metrics.cell_width = (uint32_t)ceil(logical.width / (double)PANGO_SCALE);
        metrics.ascent = ascent;
        metrics.descent = descent;
        metrics.leading = leading;
        metrics.cell_height = (uint32_t)ceil(ascent + descent + leading);
        metrics.font_size = scaled_font_size;
        metrics.font = frame_font;
        g_object_unref(layout);
    }
    if (context) g_object_unref(context);
    cairo_destroy(cr);
    cairo_surface_destroy(surface);
    return metrics;
}

int frame_pixel(Frame *frame, uint32_t x, uint32_t y, uint8_t *out) {
    if (!frame || !frame->pixels || !out) return -1;
    if (x >= frame->width || y >= frame->height) return -1;
    const uint8_t *pixel = frame->pixels + (size_t)y * frame->width * 4 + (size_t)x * 4;
    memcpy(out, pixel, 4);
    return 0;
}
